use super::*;
use crate::share::{self, Discovery, Job, Network, Peer, Session};

pub(super) struct Panel {
    paths: Vec<PathBuf>,
    folder: PathBuf,
    nets: Vec<Network>,
    index: usize,
    job: Arc<Job>,
    busy: bool,
    sending: Option<(Session, Arc<RenderImage>)>,
    discovery: Option<Discovery>,
    peer: Option<Peer>,
    code: Prompt,
    message: String,
    error: bool,
    _timer: Task<()>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.job.cancel();
    }
}
impl Workspace {
    fn close_share(&mut self, cx: &mut Context<Self>) {
        if let Some(mut panel) = self.ops.share.take() {
            panel.stop(cx);
        }
        cx.notify();
    }
    pub(in crate::panes) fn open_share(
        &mut self,
        paths: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        self.ops.menu = None;
        let tab = self.panes[self.active].read(cx).current();
        let paths = paths.unwrap_or_else(|| tab.selected_paths());
        let folder = tab.history.current().to_owned();
        if archive_source(&folder, cx).is_some()
            || paths.iter().any(|p| archive_source(p, cx).is_some())
        {
            self.ops.status = "Extract archive items before sharing.".into();
            self.ops.failed = true;
            cx.notify();
            return;
        }
        let nets = share::networks().unwrap_or_default();
        let error = nets.is_empty();
        let message = if error {
            "Connect to a private IPv4 network, then reopen Share."
        } else {
            ""
        };
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let Some(p) = s.ops.share.as_mut() else {
                            return false;
                        };
                        if let Some(d) = &mut p.discovery {
                            d.poll();
                        }
                        if p.sending
                            .as_ref()
                            .is_some_and(|(session, _)| session.remaining() == 0)
                        {
                            p.stop(cx);
                            cx.notify();
                            p.message = "Link expired. Start a new share to continue.".into();
                        }
                        if p.sending.is_some() || p.busy || p.discovery.is_some() {
                            cx.notify();
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        });
        self.ops.share = Some(Panel {
            paths,
            folder,
            nets,
            index: 0,
            job: Arc::default(),
            busy: false,
            sending: None,
            discovery: None,
            peer: None,
            code: field(String::new()),
            message: message.into(),
            error,
            _timer: timer,
        });
        cx.notify();
    }
    pub(super) fn share_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &e.keystroke;
        if k.key == "escape" {
            self.close_share(cx);
        } else if let Some(panel) = &mut self.ops.share
            && panel.peer.is_some()
            && !panel.busy
        {
            if k.key == "enter" && !e.is_held {
                self.receive_share(cx);
            } else {
                panel.code.edit(k, cx);
                if panel.code.text.len() > 8 || !panel.code.text.bytes().all(|b| b.is_ascii_digit())
                {
                    panel.code = field(String::new());
                }
            }
        }
        cx.notify();
    }
    fn send_share(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.share.as_mut() else {
            return;
        };
        let Some(&net) = p.nets.get(p.index) else {
            return;
        };
        if p.busy || p.paths.is_empty() || p.sending.is_some() {
            return;
        }
        let paths = p.paths.clone();
        let job = p.begin("Preparing a temporary copy…");
        let work = job.clone();
        let task = cx.background_spawn(async move {
            let session = share::start(&paths, net, work)?;
            let qr = share::qr(&session.url)?;
            Ok::<_, std::io::Error>((session, qr))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s.ops.share.as_mut().filter(|p| Arc::ptr_eq(&job, &p.job)) else {
                    return;
                };
                p.busy = false;
                match result {
                    Ok((session, qr)) => {
                        p.sending = Some((
                            session,
                            Arc::new(RenderImage::new(vec![image::Frame::new(qr)])),
                        ));
                        p.message.clear();
                    }
                    Err(e) => p.fail(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn receive_share(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.share.as_mut() else {
            return;
        };
        let Some(peer) = p.peer.clone() else { return };
        if p.busy {
            return;
        }
        let folder = p.folder.clone();
        let code = p.code.text.clone();
        let job = p.begin("Receiving…");
        let work = job.clone();
        let task = cx.background_spawn(async move { peer.receive(&code, &folder, &work) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s.ops.share.as_mut().filter(|p| Arc::ptr_eq(&job, &p.job)) else {
                    return;
                };
                p.busy = false;
                p.code = field(String::new());
                match result {
                    Ok(path) => {
                        p.discovery = None;
                        p.peer = None;
                        p.message = format!("Saved and verified · {}", path.display());
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| {
                                if Some(b.current().history.current()) == path.parent() {
                                    b.refresh(cx)
                                }
                            });
                        }
                    }
                    Err(e) => p.fail(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Panel {
    fn stop(&mut self, cx: &mut Context<Workspace>) {
        if let Some((_, image)) = self.sending.take() {
            cx.drop_image(image, None);
        }
    }
    fn begin(&mut self, message: &str) -> Arc<Job> {
        self.busy = true;
        self.job = Arc::default();
        self.error = false;
        self.message = message.into();
        self.job.clone()
    }
    fn fail(&mut self, error: impl ToString) {
        self.message = error.to_string();
        self.error = true;
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let note = |text: String| div().text_xs().text_color(rgb(t.muted)).child(text);
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(548.))
            .p_5()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text))
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("FilePika Share"),
                    )
                    .child(
                        button(
                            "close-share",
                            if self.sending.is_some() {
                                "Stop sharing"
                            } else if self.busy {
                                "Cancel"
                            } else {
                                "Close"
                            },
                            t,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.close_share(cx);
                            cx.notify();
                        })),
                    ),
            );
        if let Some((session, qr)) = &self.sending {
            let left = session.remaining();
            card=card.child(div().truncate().font_weight(FontWeight::BOLD).child(session.name().to_owned()))
                .child(div().flex().items_center().gap_4()
                    .child(img(qr.clone()).size(px(212.)).flex_shrink_0())
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_2()
                        .child("Scan on the same Wi-Fi")
                        .child(note(format!("{} · expires in {}:{:02}",view::bytes(session.size()),left/60,left%60)))
                        .child(button("share-link","Copy link",t).bg(rgb(t.active)).on_click(cx.listener(|s,_,_,cx|{
                            if let Some(p)=&mut s.ops.share && let Some((session,_))=&p.sending{
                                cx.write_to_clipboard(ClipboardItem::new_string(session.url.clone()));
                                p.message="Link copied. Anyone with the link on this network can download.".into();cx.notify();
                            }
                        })))
                        .child(note(if session.discoverable{format!("Nearby ID · {}",session.id)}else{"Discovery unavailable. Use QR or link.".into()}))
                        .when(session.discoverable,|el|el.child(div().text_lg().text_color(rgb(t.accent)).child(format!("Code   {}",session.pin()))))
                        .child(note(format!("Sent {} · {} completed",view::bytes(session.sent()),session.completed())))))
                .child(note("Temporary HTTPS certificate. Check its SHA-256 fingerprint if your browser shows a warning.".into()))
                .child(note(format!("{}\n{}",&session.fingerprint[..32],&session.fingerprint[32..])));
        } else if self.busy {
            let (done, total) = self.job.progress();
            if total > 0 {
                card = card.child(note(format!(
                    "{} of {}",
                    view::bytes(done),
                    view::bytes(total)
                )));
            }
        } else if let Some(discovery) = &self.discovery {
            card = card.child(note(format!("Receive in {}", self.folder.display())).truncate());
            if let Some(peer) = &self.peer {
                card = card
                    .child(format!(
                        "Match ID {} with the sender before entering the code.",
                        peer.id()
                    ))
                    .child(self.code.input(t))
                    .child(
                        button("share-download", "Receive file", t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| s.receive_share(cx))),
                    );
            } else {
                let mut list = div()
                    .id("nearby")
                    .max_h(px(205.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1();
                if discovery.peers.is_empty() {
                    list = list.child("Looking for nearby shares on this network…");
                }
                for (i, peer) in discovery.peers.iter().enumerate() {
                    let peer = peer.clone();
                    list = list.child(
                        div()
                            .id(("peer", i))
                            .p_2()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(rgb(t.surface))
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .child(format!("{}   ·   {}", peer.id(), peer.address.ip()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.ops.share {
                                    p.peer = Some(peer.clone());
                                    cx.notify();
                                }
                            })),
                    );
                }
                card = card.child(list);
            }
            card = card.child(button("share-back", "Back", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.share {
                        if p.peer.take().is_none() {
                            p.discovery = None;
                        }
                        p.code = field(String::new());
                        p.message.clear();
                        cx.notify();
                    }
                },
            )));
        } else {
            let mut list = div()
                .id("share-items")
                .max_h(px(120.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1();
            for path in self.paths.iter().take(100) {
                list = list.child(div().truncate().child(path.display().to_string()));
            }
            if self.paths.len() > 100 {
                list = list.child(format!("And {} more items", self.paths.len() - 100));
            }
            if self.paths.is_empty() {
                list = list.child("Select files or drag them onto FilePika Share in the sidebar.");
            }
            card=card.child(format!("{} selected · Folders and groups travel as a ZIP",self.paths.len())).child(list)
                .child(note("Use a trusted network. Starting a share advertises a nearby ID for 15 minutes. Anyone on this network with the link or code can download the selection, including hidden files in folders.".into()));
            if let Some(net) = self.nets.get(self.index) {
                card = card.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(format!("Network · {}", net.ip))
                        .when(self.nets.len() > 1, |row| {
                            row.child(button("share-ip", "Change network", t).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.share {
                                        p.index = (p.index + 1) % p.nets.len();
                                        cx.notify();
                                    }
                                }),
                            ))
                        }),
                );
                card =
                    card.child(
                        div()
                            .flex()
                            .gap_2()
                            .when(!self.paths.is_empty(), |row| {
                                row.child(
                                    button("share-start", "Start sharing", t)
                                        .bg(rgb(t.active))
                                        .on_click(cx.listener(|s, _, _, cx| s.send_share(cx))),
                                )
                            })
                            .child(button("share-receive", "Receive nearby", t).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.share {
                                        p.message.clear();
                                        match Discovery::start(p.nets[p.index]) {
                                            Ok(d) => p.discovery = Some(d),
                                            Err(e) => p.fail(e),
                                        }
                                        cx.notify();
                                    }
                                }),
                            )),
                    );
            }
        }
        if !self.message.is_empty() {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(rgb(if self.error { t.error } else { t.muted }))
                    .child(self.message.clone()),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("share-scroll")
                    .max_h(relative(0.95))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;
    #[gpui::test]
    fn share_opens_on_selection_without_starting_server(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let item = tmp.path().join("share.txt");
        std::fs::write(&item, b"test").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down ctrl-shift-s");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.share.as_ref().unwrap();
            assert_eq!(p.paths, vec![item]);
            assert!(!p.busy && p.sending.is_none() && p.discovery.is_none());
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.share.is_none()));
    }
}
