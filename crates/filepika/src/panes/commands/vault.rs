use super::*;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod biometrics;
use filepika_core::operations::{
    child,
    vault::{Edit, Vault},
};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Create,
    Unlock,
    Browse,
    Folder,
    Password,
    Remove,
}
#[derive(Clone, Copy)]
enum Pick {
    Files,
    Folder,
    Export,
}
enum Work {
    #[cfg(any(windows, target_os = "macos"))]
    Resume(Arc<filepika_core::operations::vault::UnlockTicket>),
    Create(PathBuf, Zeroizing<String>, Vec<PathBuf>),
    Unlock(PathBuf, Zeroizing<String>),
    Edit(Edit),
    Export(PathBuf, PathBuf),
}

pub(super) struct Panel {
    page: Page,
    base: PathBuf,
    sources: Vec<PathBuf>,
    fields: [Prompt; 3],
    focus: usize,
    vault: Option<Vault>,
    folder: PathBuf,
    offset: usize,
    selected: Option<PathBuf>,
    job: Option<Arc<Control>>,
    last: Instant,
    streaming: bool,
    message: String,
    error: bool,
    _timer: Task<()>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel()
        }
        self.clear_fields();
    }
}
impl Panel {
    fn clear_fields(&mut self) {
        for input in &mut self.fields {
            input.text.zeroize();
            input.selection = 0..0;
        }
    }
    fn change(&mut self, page: Page) {
        self.clear_fields();
        self.page = page;
        self.focus = if matches!(page, Page::Password | Page::Unlock) {
            1
        } else {
            0
        };
        self.message.clear();
        self.error = false;
        self.last = Instant::now();
    }
    fn fail(&mut self, err: impl ToString) {
        self.error = true;
        self.message = err.to_string();
    }
    fn prepare(&mut self) -> Result<Work, String> {
        let folder = self.folder.clone();
        match self.page {
            Page::Browse => Err("Select an action.".into()),
            Page::Remove => Ok(Work::Edit(Edit::Remove(
                self.selected.clone().ok_or("Choose an item.")?,
            ))),
            Page::Folder => Ok(Work::Edit(Edit::Folder(
                child(&folder, self.fields[0].text.trim()).map_err(|e| e.to_string())?,
            ))),
            Page::Unlock => {
                if self.fields[1].text.is_empty() {
                    return Err("Enter your passphrase.".into());
                }
                Ok(Work::Unlock(
                    self.base.clone(),
                    Zeroizing::new(std::mem::take(&mut self.fields[1].text)),
                ))
            }
            Page::Password | Page::Create => {
                if self.fields[1].text.trim().chars().count() < 12 {
                    return Err("Use at least 12 characters.".into());
                }
                if self.fields[1].text != self.fields[2].text {
                    return Err("Passphrases do not match.".into());
                }
                if self.page == Page::Password {
                    return Ok(Work::Edit(Edit::Password(Zeroizing::new(std::mem::take(
                        &mut self.fields[1].text,
                    )))));
                }
                let name = self.fields[0].text.trim();
                if name.is_empty() {
                    return Err("Enter a vault name.".into());
                }
                let file = if name.to_ascii_lowercase().ends_with(".fpvault") {
                    name.to_string()
                } else {
                    format!("{name}.fpvault")
                };
                let path = child(&self.base, &file).map_err(|e| e.to_string())?;
                Ok(Work::Create(
                    path,
                    Zeroizing::new(std::mem::take(&mut self.fields[1].text)),
                    self.sources.clone(),
                ))
            }
        }
    }
    fn range(&self) -> std::ops::Range<usize> {
        match self.page {
            Page::Create => 0..3,
            Page::Folder => 0..1,
            Page::Unlock => 1..2,
            Page::Password => 1..3,
            _ => 0..0,
        }
    }
    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) >= Duration::from_secs(300)
    }
}

impl Workspace {
    pub(super) fn open_vault(&mut self, cx: &mut Context<Self>) {
        self.vault_from(None, cx);
    }
    pub(in crate::panes) fn vault_from(
        &mut self,
        selected: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.ops.menu = None;
        let tab = self.panes[self.active].read(cx).current();
        let mut base = tab.history.current().to_path_buf();
        let sources = selected.map_or_else(|| tab.selected_paths(), |p| vec![p]);
        if self.ops.running.is_some()
            || archive_source(&base, cx).is_some()
            || sources.iter().any(|p| archive_source(p, cx).is_some())
        {
            self.ops.status = "Open a local folder and finish file operations first.".into();
            cx.notify();
            return;
        }
        let unlock = sources.len() == 1
            && (tab
                .selected_entries()
                .iter()
                .all(|e| e.path != sources[0] || !e.folder))
            && sources[0]
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("fpvault"));
        if unlock {
            base = sources[0].clone()
        }
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |s, cx| {
                        if s.ops
                            .vault
                            .as_ref()
                            .is_some_and(|p| !p.streaming && p.expired(Instant::now()))
                        {
                            s.ops.vault = None;
                            s.ops.status =
                                "Secure Vault locked after 5 minutes of inactivity.".into();
                            cx.notify();
                        }
                        s.ops.vault.is_some()
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        });
        self.ops.vault = Some(Panel {
            page: if unlock { Page::Unlock } else { Page::Create },
            base,
            sources,
            fields: [
                field("Private".into()),
                field(String::new()),
                field(String::new()),
            ],
            focus: usize::from(unlock),
            vault: None,
            folder: PathBuf::new(),
            offset: 0,
            selected: None,
            job: None,
            last: Instant::now(),
            streaming: false,
            message: String::new(),
            error: false,
            _timer: timer,
        });
        cx.notify();
    }
    pub(super) fn vault_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &e.keystroke;
        let Some(p) = &mut self.ops.vault else { return };
        if k.key == "escape" || p.expired(Instant::now()) {
            self.ops.vault = None;
            cx.notify();
            return;
        }
        p.last = Instant::now();
        if p.job.is_some() {
            return;
        }
        let range = p.range();
        match k.key.as_str() {
            "enter" if !e.is_held && !range.is_empty() => self.submit_vault(cx),
            "tab" if !range.is_empty() => {
                p.focus = if p.focus + 1 == range.end {
                    range.start
                } else {
                    p.focus + 1
                }
            }
            "backspace" if p.page == Page::Browse => {
                p.folder.pop();
                p.offset = 0;
                p.selected = None;
            }
            _ if !range.is_empty() => {
                let field = &mut p.fields[p.focus];
                field.edit(k, cx);
                if field.text.len() > 1024 {
                    field.text.zeroize();
                    field.selection = 0..0;
                    p.fail("Input too long. Try again.")
                }
            }
            _ => {}
        }
        cx.notify();
    }
    fn submit_vault(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.vault.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        match p.prepare() {
            Ok(work) => self.run_vault(work, cx),
            Err(e) => p.fail(e),
        }
        cx.notify();
    }
    fn pick_vault(&mut self, kind: Pick, cx: &mut Context<Self>) {
        let Some(p) = self
            .ops
            .vault
            .as_mut()
            .filter(|p| p.vault.is_some() && p.job.is_none())
        else {
            return;
        };
        let job = Arc::new(Control::default());
        p.job = Some(job.clone());
        p.last = Instant::now();
        p.message = "Choose a location…".into();
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: matches!(kind, Pick::Files),
            directories: !matches!(kind, Pick::Files),
            multiple: matches!(kind, Pick::Files),
            prompt: Some(
                match kind {
                    Pick::Files => "Import copies",
                    Pick::Folder => "Import folder including hidden items",
                    Pick::Export => "Export plaintext here",
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s
                    .ops
                    .vault
                    .as_mut()
                    .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job)))
                else {
                    return;
                };
                p.job = None;
                p.message.clear();
                cx.notify();
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let work = match kind {
                            Pick::Export => {
                                Work::Export(p.selected.clone().unwrap(), paths[0].clone())
                            }
                            _ => Work::Edit(Edit::Import {
                                folder: p.folder.clone(),
                                sources: paths,
                            }),
                        };
                        s.run_vault(work, cx);
                    }
                    Ok(Err(e)) => p.fail(e),
                    _ => {}
                }
            });
        })
        .detach();
    }
    fn run_vault(&mut self, work: Work, cx: &mut Context<Self>) {
        let Some(p) = self.ops.vault.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        p.clear_fields();
        #[cfg(any(windows, target_os = "macos"))]
        let edit = match &work {
            Work::Edit(e) => Some(matches!(e, Edit::Password(_))),
            _ => None,
        };
        #[cfg(any(windows, target_os = "macos"))]
        if matches!(edit, Some(true))
            && self
                .ops
                .quick_unlock
                .as_ref()
                .is_some_and(|q| p.vault.as_ref().is_some_and(|v| q.matches(v.path())))
        {
            self.ops.quick_unlock = None;
        }
        let mut vault = p.vault.take();
        p.last = Instant::now();
        p.error = false;
        p.message = match &work {
            #[cfg(any(windows, target_os = "macos"))]
            Work::Resume(_) => "Unlocking…",
            Work::Unlock(..) => "Unlocking…",
            Work::Export(..) => "Exporting plaintext…",
            _ => "Encrypting changes…",
        }
        .into();
        let control = Arc::new(Control::default());
        p.job = Some(control.clone());
        p.streaming = true;
        let worker = control.clone();
        let task = cx.background_spawn(async move {
            let result = match work {
                #[cfg(any(windows, target_os = "macos"))]
                Work::Resume(ticket) => ticket.reopen(&worker).map(|v| {
                    vault = Some(v);
                    "Vault unlocked."
                }),
                Work::Create(path, pass, paths) => {
                    Vault::create(path, pass, &paths, &worker).map(|v| {
                        vault = Some(v);
                        "Vault created. Originals unchanged."
                    })
                }
                Work::Unlock(path, pass) => Vault::unlock(path, pass, &worker).map(|v| {
                    vault = Some(v);
                    "Vault unlocked."
                }),
                Work::Edit(edit) => vault
                    .as_mut()
                    .unwrap()
                    .edit(edit, &worker)
                    .map(|_| "Encrypted changes saved."),
                Work::Export(path, dest) => vault
                    .as_ref()
                    .unwrap()
                    .export(&path, &dest, &worker)
                    .map(|_| "Plaintext copy exported."),
            };
            (vault, result)
        });
        cx.spawn(async move |this, cx| {
            let (vault, result) = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s
                    .ops
                    .vault
                    .as_mut()
                    .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &control)))
                else {
                    return;
                };
                p.job = None;
                p.streaming = false;
                if p.expired(Instant::now()) {
                    s.ops.vault = None;
                    s.ops.status = match result {
                        Ok(msg) => format!("{msg} Vault locked after inactivity."),
                        Err(_) => "Vault operation failed. Locked after inactivity.".into(),
                    };
                    cx.notify();
                    return;
                }
                p.vault = vault;
                if p.vault.is_some() {
                    p.change(Page::Browse);
                    p.selected = None;
                }
                match result {
                    Ok(message) => {
                        #[cfg(any(windows, target_os = "macos"))]
                        if let Some(v) = p.vault.as_ref() {
                            if let Some(changed) = edit {
                                biometrics::QuickUnlock::refresh(
                                    &mut s.ops.quick_unlock,
                                    v,
                                    changed,
                                );
                            } else if s.ops.quick_unlock.as_ref().is_some_and(|q| q.stale_for(v)) {
                                s.ops.quick_unlock = None;
                            }
                        }
                        p.message = message.into();
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| b.refresh(cx));
                        }
                    }
                    Err(e) => p.fail(e),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
}
impl Panel {
    pub(super) fn card(
        &self,
        t: Palette,
        cx: &mut Context<Workspace>,
        #[cfg(any(windows, target_os = "macos"))] quick: Option<&biometrics::QuickUnlock>,
    ) -> Div {
        let note = |text: String| div().text_xs().text_color(rgb(t.muted)).child(text);
        let busy = self.job.is_some();
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(570.))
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
                            .child("Secure Vault"),
                    )
                    .child(
                        button(
                            "vault-lock",
                            if busy {
                                "Cancel & lock"
                            } else if self.vault.is_some() {
                                "Lock now"
                            } else {
                                "Cancel"
                            },
                            t,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.ops.vault = None;
                            cx.notify()
                        })),
                    ),
            );
        if !busy {
            if let Some(v) = &self.vault {
                card = card
                    .child(div().truncate().text_color(rgb(t.accent)).child(format!(
                        "{} / {}",
                        v.path().file_name().unwrap().to_string_lossy(),
                        self.folder.display()
                    )))
                    .child(note(format!(
                        "{} · Auto-lock after 5 minutes idle",
                        view::bytes(v.bytes())
                    )));
            }
            if self.page == Page::Browse {
                card = self.browse(card, t, cx);
            } else {
                let action = match self.page {
                    Page::Create => "Create vault",
                    Page::Unlock => "Unlock",
                    Page::Password => "Change passphrase",
                    Page::Folder => "Create folder",
                    Page::Remove => "Remove permanently",
                    Page::Browse => unreachable!(),
                };
                if self.vault.is_none() {
                    card = card.child(note(self.base.display().to_string()).truncate());
                }
                card=card.child(match self.page{
                    Page::Create=>note(format!("Create a .fpvault here with {} selected items, including hidden folder contents. Originals remain in place. To unlock an existing vault, select it first.",self.sources.len())),
                    Page::Unlock=>note("File data streams from the encrypted vault. Exports are plaintext.".into()),
                    Page::Remove=>note(format!("Remove {} and all its contents from this vault? This cannot be undone.",self.selected.as_ref().unwrap().display())),
                    Page::Password=>note("Use a new passphrase. Previous copies still use the old one.".into()),
                    _=>note("Create a virtual folder inside the vault.".into())
                });
                for i in self.range() {
                    let input = &self.fields[i];
                    let visible = if i == 0 {
                        input.input(t)
                    } else {
                        let mut masked = field("•".repeat(input.text.chars().count()));
                        let offset = |n| input.text[..n].chars().count() * "•".len();
                        masked.selection =
                            offset(input.selection.start)..offset(input.selection.end);
                        masked.input(t)
                    };
                    card = card
                        .child(match i {
                            0 => "Name",
                            1 => "Passphrase",
                            _ => "Confirm passphrase",
                        })
                        .child(
                            visible
                                .id(("vault-field", i))
                                .when(self.focus != i, |el| el.opacity(0.65))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.vault {
                                        p.focus = i;
                                        p.last = Instant::now();
                                        cx.notify()
                                    }
                                })),
                        );
                }
                if matches!(self.page, Page::Create | Page::Password) {
                    card = card.child(note(
                        "Use 12 or more characters. A lost passphrase cannot be recovered.".into(),
                    ));
                }
                card = card.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .when(self.vault.is_some(), |row| {
                            row.child(button("vault-back", "Back", t).on_click(cx.listener(
                                |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.vault {
                                        p.change(Page::Browse);
                                        cx.notify()
                                    }
                                },
                            )))
                        })
                        .child(
                            button("vault-submit", action, t)
                                .bg(rgb(if self.page == Page::Remove {
                                    t.error
                                } else {
                                    t.active
                                }))
                                .on_click(cx.listener(|s, _, _, cx| s.submit_vault(cx))),
                        ),
                );
            }
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            card = self.biometric_controls(card, quick, t, cx);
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
                    .id("vault-scroll")
                    .max_h(relative(0.96))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
    fn browse(&self, mut card: Div, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let v = self.vault.as_ref().unwrap();
        let mut tools = div().flex().items_center().gap_1();
        if !self.folder.as_os_str().is_empty() {
            tools = tools.child(button("vault-up", "Up", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.vault {
                        p.folder.pop();
                        p.offset = 0;
                        p.selected = None;
                        p.last = Instant::now();
                        cx.notify()
                    }
                },
            )));
        }
        for (id, label, kind) in [
            ("vault-files", "Add files", Pick::Files),
            ("vault-folder", "Add folder", Pick::Folder),
        ] {
            tools = tools.child(
                button(id, label, t)
                    .bg(rgb(t.active))
                    .on_click(cx.listener(move |s, _, _, cx| s.pick_vault(kind, cx))),
            );
        }
        for (id, label, page) in [
            ("vault-new", "New folder", Page::Folder),
            ("vault-pass", "Passphrase", Page::Password),
        ] {
            tools = tools.child(
                button(id, label, t).on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.vault {
                        p.change(page);
                        cx.notify()
                    }
                })),
            );
        }
        let mut list = div().id("vault-items").max_h(px(260.)).overflow_y_scroll();
        let mut empty = true;
        const PAGE: usize = 100;
        let count = v.list(&self.folder).count();
        let offset = self.offset.min(count.saturating_sub(1) / PAGE * PAGE);
        if count > PAGE {
            let mut pager = div().flex().gap_2().items_center().child(format!(
                "{}–{} of {}",
                offset + 1,
                (offset + PAGE).min(count),
                count
            ));
            for (id, label, next) in [
                ("vault-prev", "Previous", offset.saturating_sub(PAGE)),
                ("vault-next", "Next", offset + PAGE),
            ] {
                if next != offset && next < count {
                    pager = pager.child(button(id, label, t).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(p) = &mut s.ops.vault {
                                p.offset = next;
                                p.selected = None;
                                p.last = Instant::now();
                                cx.notify()
                            }
                        },
                    )));
                }
            }
            card = card.child(pager);
        }
        for (i, (path, size)) in v.list(&self.folder).enumerate().skip(offset).take(PAGE) {
            empty = false;
            let selected = self.selected.as_deref() == Some(path);
            let path = path.to_path_buf();
            let folder = path.clone();
            list = list.child(
                div()
                    .id(("vault-row", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if selected { t.active } else { t.surface }))
                    .hover(move |el| el.bg(rgb(t.hover)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(path.file_name().unwrap().to_string_lossy().into_owned()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(size.map_or_else(|| "Folder".into(), |n| view::bytes(n))),
                    )
                    .when(size.is_none(), |row| {
                        row.child(
                            div()
                                .id(("vault-enter", i))
                                .px_2()
                                .text_color(rgb(t.accent))
                                .child("Open →")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(p) = &mut s.ops.vault {
                                        p.folder = folder.clone();
                                        p.offset = 0;
                                        p.selected = None;
                                        p.last = Instant::now();
                                        cx.notify()
                                    }
                                })),
                        )
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.ops.vault {
                            p.selected = Some(path.clone());
                            p.last = Instant::now();
                            cx.notify()
                        }
                    })),
            );
        }
        if empty {
            list = list.child(
                div()
                    .p_4()
                    .bg(rgb(t.surface))
                    .rounded_md()
                    .child("Empty folder. Add files to store encrypted copies."),
            )
        }
        card = card
            .child(tools)
            .child(list)
            .child(div().text_xs().text_color(rgb(t.muted)).child(
                "Imports include hidden items. Originals stay in place. Exports are unencrypted.",
            ));
        if self.selected.is_some() {
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("vault-export", "Export plaintext…", t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| s.pick_vault(Pick::Export, cx))),
                    )
                    .child(button("vault-remove", "Remove…", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.ops.vault {
                                p.change(Page::Remove);
                                cx.notify()
                            }
                        },
                    ))),
            );
        }
        card.child(
            button("vault-share", "Lock & share encrypted vault", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = s.ops.vault.take()
                        && let Some(v) = p.vault.as_ref()
                    {
                        let path = v.path().to_owned();
                        drop(p);
                        s.open_share(Some(vec![path]), cx)
                    }
                },
            )),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::{Duration, Workspace};
    use gpui::{Modifiers, TestAppContext};
    #[gpui::test]
    fn vault_create_lock_and_share(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("notes.txt");
        std::fs::write(&source, "sample").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-shift-u tab a b c d e f g h i j k l tab x enter");
        cx.run_until_parked();
        let path = tmp.path().join("Private.fpvault");
        assert!(!path.exists());
        ws.read_with(cx, |s, _| {
            let p = s.ops.vault.as_ref().unwrap();
            assert!(p.message.contains("match"));
            assert!(!p.expired(p.last + Duration::from_secs(299)));
            assert!(p.expired(p.last + Duration::from_secs(300)));
        });
        cx.simulate_keystrokes("ctrl-a a b c d e f g h i j k l enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.vault.as_ref().unwrap();
            assert!(p.fields.iter().all(|field| field.text.is_empty()));
            assert_eq!(p.vault.as_ref().unwrap().bytes(), 6);
        });
        assert!(path.exists());
        assert_eq!(std::fs::read_to_string(source).unwrap(), "sample");
        let button = cx.debug_bounds("vault-share").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.vault.is_none());
            assert!(s.ops.share.is_some());
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.panes[0].update(cx, |b, cx| {
                let tab = b.current();
                let i = tab
                    .visible
                    .iter()
                    .position(|&i| tab.listing.entries[i].path == path)
                    .unwrap();
                b.open(i, cx);
            });
        });
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(matches!(
                s.ops.vault.as_ref().unwrap().page,
                super::Page::Unlock
            ))
        });
        cx.simulate_keystrokes("a b c d e f g h i j k l enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(
                s.ops
                    .vault
                    .as_ref()
                    .unwrap()
                    .vault
                    .as_ref()
                    .unwrap()
                    .bytes(),
                6
            )
        });
        cx.simulate_keystrokes("escape ctrl-shift-p v a u l t enter escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.vault.is_none()));
    }
}
