use super::*;

// GPUI 0.3 translates native file drags after checking input modality.
// Forward the first pointer movement so a keyboard-opened shelf accepts the drop.
fn external_hover(e: &DragMoveEvent<ExternalPaths>, window: &mut Window, cx: &mut App) {
    if window.last_input_was_keyboard() && e.bounds.contains(&e.event.position) {
        let event = e.event.clone();
        window.defer(cx, move |window, cx| {
            if window.last_input_was_keyboard() {
                window.dispatch_event(PlatformInput::MouseMove(event), cx);
            }
        });
    }
}

pub(super) struct Floating(WeakEntity<Workspace>);
impl Render for Floating {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.global::<Settings>().palette();
        let mut root = div()
            .size_full()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text))
            .text_sm()
            .flex()
            .flex_col()
            .gap_2()
            .p_3();
        if let Some(owner) = self.0.upgrade() {
            let shelf = &owner.read(cx).ops.shelf;
            let item = shelf.current();
            root = root
                .child(
                    div()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                        .font_weight(FontWeight::BOLD)
                        .truncate()
                        .child(format!("⠿  {} · {}", item.name, item.paths.len())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .id("floating-list")
                        .overflow_y_scroll()
                        .children(
                            item.paths
                                .iter()
                                .map(|p| div().truncate().child(p.display().to_string())),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child(shelf.message.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            button("float-clip", "Add clipboard", t).on_click(cx.listener(
                                |s, _, _, cx| {
                                    let _ = s.0.update(cx, |w, cx| w.add_clipboard(cx));
                                },
                            )),
                        )
                        .child(button("float-dock", "Dock", t).on_click(cx.listener(
                            |s, _, win, cx| {
                                let _ = s.0.update(cx, |w, cx| w.show_shelf(false, cx));
                                win.remove_window();
                            },
                        ))),
                );
        }
        root.id("floating-drop")
            .on_drag_move::<ExternalPaths>(external_hover)
            .drag_over::<ExternalPaths>(move |v, _, _, _| v.bg(rgb(t.active)))
            .on_drop(cx.listener(|s, p: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                let _ = s.0.update(cx, |w, cx| {
                    w.ops.shelf.add(p.paths().to_vec(), cx);
                    cx.notify()
                });
            }))
            .on_drop(cx.listener(|s, p: &FileDrag, _, cx| {
                cx.stop_propagation();
                if let Some(paths) = p.paths() {
                    let _ = s.0.update(cx, |w, cx| {
                        w.ops.shelf.add(paths, cx);
                        cx.notify()
                    });
                }
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child("Drop files here · Dock for batch actions"),
            )
    }
}
impl Workspace {
    fn float_shelf(&mut self, cx: &mut Context<Self>) {
        if self
            .ops
            .shelf
            .floating
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some()
        {
            return;
        }
        let owner = cx.entity();
        let bounds = Bounds::centered(None, size(px(360.), px(310.)), cx);
        let result = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                kind: WindowKind::PopUp,
                window_min_size: Some(size(px(300.), px(200.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("FilePika Shelf");
                cx.new(|cx| {
                    cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                    cx.observe_release_in(&owner, window, |_, _, win, _| win.remove_window())
                        .detach();
                    Floating(owner.downgrade())
                })
            },
        );
        self.ops.shelf.visible = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(handle) => {
                        s.ops.shelf.floating = handle.entity(cx).ok().map(|e| e.downgrade())
                    }
                    Err(e) => {
                        s.ops.shelf.message = e.to_string();
                        s.ops.shelf.visible = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(in crate::panes) fn shelf_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let shelf = &self.ops.shelf;
        if !shelf.visible {
            return None;
        }
        let history = shelf.showing_history;
        let mut card = div()
            .absolute()
            .right_3()
            .top(px(54.))
            .w(px(390.))
            .max_h(relative(0.81))
            .occlude()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.canvas))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        button("shelf-tab", "Shelf", t)
                            .when(!history, |d| d.bg(rgb(t.active)))
                            .on_click(cx.listener(|s, _, _, cx| s.show_shelf(false, cx))),
                    )
                    .child(
                        button("shelf-history", "Clipboard history", t)
                            .when(history, |d| d.bg(rgb(t.active)))
                            .on_click(cx.listener(|s, _, _, cx| s.show_shelf(true, cx))),
                    )
                    .child(div().flex_1())
                    .child(button("shelf-close", "Close", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.shelf.visible = false;
                            s.ops.shelf.edit = None;
                            cx.notify()
                        },
                    ))),
            );
        if !shelf.message.is_empty() {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child(shelf.message.clone()),
            )
        }
        let list = div()
            .id("shelf-items")
            .min_h(px(56.))
            .max_h(px(205.))
            .overflow_y_scroll();
        if history {
            return Some(
                card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child("Last 30 file selections · Restored as copies"),
                )
                .child(
                    list.when(shelf.history.is_empty(), |d| {
                        d.child("Copy or cut files to start your history.")
                    })
                    .children(shelf.history.iter().enumerate().map(|(i, (paths, mode))| {
                        let name = if *mode == Transfer::Copy {
                            "Copy"
                        } else {
                            "Cut"
                        };
                        let a = paths.clone();
                        let b = paths.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().flex_1().min_w_0().text_xs().truncate().child(format!(
                                "{name} · {} · {}",
                                paths.len(),
                                paths[0].display()
                            )))
                            .child(
                                button("restore", "Copy", t)
                                    .id(("history-copy", i))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.restore_copy(a.clone(), cx)
                                    })),
                            )
                            .child(button("collect", "Add", t).id(("history-add", i)).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    s.ops.shelf.add(b.clone(), cx);
                                    cx.notify()
                                }),
                            ))
                    })),
                )
                .child(
                    button("history-clear", "Clear history", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.shelf.history.clear();
                            s.ops.shelf.message.clear();
                            cx.notify()
                        },
                    )),
                ),
            );
        }
        let item = shelf.current();
        let count = shelf.data.items.len();
        if let Some(edit) = &shelf.edit {
            return Some(
                card.child("Shelf name · Enter to save · Esc to cancel")
                    .child(edit.input(t)),
            );
        }
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    button("shelf-prev", "‹", t).on_click(cx.listener(move |s, _, _, cx| {
                        let sh = &mut s.ops.shelf;
                        sh.data.active = (sh.data.active + count - 1) % count;
                        sh.message.clear();
                        sh.save();
                        cx.notify()
                    })),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("{} · {}", item.name, item.paths.len())),
                )
                .child(
                    button("shelf-next", "›", t).on_click(cx.listener(move |s, _, _, cx| {
                        let sh = &mut s.ops.shelf;
                        sh.data.active = (sh.data.active + 1) % count;
                        sh.message.clear();
                        sh.save();
                        cx.notify()
                    })),
                )
                .child(
                    button("shelf-new", "New", t).on_click(cx.listener(|s, _, _, cx| {
                        let sh = &mut s.ops.shelf;
                        let mut n = sh.data.items.len() + 1;
                        while sh
                            .data
                            .items
                            .iter()
                            .any(|i| i.name.eq_ignore_ascii_case(&format!("Shelf {n}")))
                        {
                            n += 1
                        }
                        let name = format!("Shelf {n}");
                        sh.edit = Some(field(name.clone()));
                        sh.data.active = sh.data.items.len();
                        sh.data.items.push(Shelf {
                            name,
                            paths: vec![],
                        });
                        sh.save();
                        cx.notify();
                    })),
                )
                .child(
                    button("shelf-rename", "Rename", t).on_click(cx.listener(|s, _, _, cx| {
                        s.ops.shelf.edit = Some(field(s.ops.shelf.current().name.clone()));
                        cx.notify()
                    })),
                ),
        );
        let zone = div()
            .id("shelf-drop")
            .debug_selector(|| "shelf-drop".into())
            .p_2()
            .rounded_md()
            .bg(rgb(t.surface))
            .drag_over::<FileDrag>(move |v, _, _, _| v.bg(rgb(t.active)))
            .on_drag_move::<ExternalPaths>(external_hover)
            .drag_over::<ExternalPaths>(move |v, _, _, _| v.bg(rgb(t.active)))
            .on_drop(cx.listener(|s, p: &FileDrag, _, cx| {
                cx.stop_propagation();
                if let Some(paths) = p.paths() {
                    s.ops.shelf.add(paths, cx);
                    cx.notify()
                }
            }))
            .on_drop(cx.listener(|s, p: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                s.ops.shelf.add(p.paths().to_vec(), cx);
                cx.notify()
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child("Drop files or folders here · Originals stay in place"),
            )
            .child(list.children(item.paths.iter().enumerate().map(|(i, p)| {
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div().truncate().child(
                                    p.file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned(),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(rgb(t.muted))
                                    .child(p.parent().unwrap_or(p).display().to_string()),
                            ),
                    )
                    .child(
                        button("remove-ref", "×", t)
                            .id(("shelf-remove", i))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let sh = &mut s.ops.shelf;
                                if i < sh.current().paths.len() {
                                    sh.current_mut().paths.remove(i);
                                    sh.save();
                                    cx.notify()
                                }
                            })),
                    )
            })));
        card = card.child(zone).child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(
                    button("shelf-add", "Add selection", t)
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| s.add_selection(cx))),
                )
                .child(
                    button("shelf-paste", "Add clipboard", t)
                        .on_click(cx.listener(|s, _, _, cx| s.add_clipboard(cx))),
                )
                .child(
                    button("shelf-pin", "Pin", t)
                        .on_click(cx.listener(|s, _, _, cx| s.float_shelf(cx))),
                ),
        );
        if item.paths.is_empty() {
            if count > 1 {
                card = card.child(button("shelf-delete", "Delete empty shelf", t).on_click(
                    cx.listener(|s, _, _, cx| {
                        let sh = &mut s.ops.shelf;
                        if sh.current().paths.is_empty() && sh.data.items.len() > 1 {
                            sh.data.items.remove(sh.data.active);
                            sh.data.active = 0;
                            sh.save();
                            cx.notify();
                        }
                    }),
                ))
            }
        } else {
            card = card
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(rgb(t.muted))
                        .child(format!(
                            "Destination · {}",
                            self.panes[self.active]
                                .read(cx)
                                .current()
                                .history
                                .current()
                                .display()
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(
                            [
                                ("shelf-copy", "Copy here", Action::Copy),
                                ("shelf-move", "Move here", Action::Move),
                                ("shelf-clip", "Clipboard", Action::Clipboard),
                                ("shelf-zip", "Compress", Action::Zip),
                                ("shelf-encrypt", "Encrypt", Action::Encrypt),
                                ("shelf-share", "Share", Action::Share),
                            ]
                            .into_iter()
                            .map(|(id, label, action)| {
                                button(id, label, t).bg(rgb(t.surface)).on_click(
                                    cx.listener(move |s, _, _, cx| s.shelf_action(action, cx)),
                                )
                            }),
                        )
                        .child(button("shelf-clear", "Clear", t).on_click(cx.listener(
                            |s, _, _, cx| {
                                let sh = &mut s.ops.shelf;
                                sh.current_mut().paths.clear();
                                sh.message.clear();
                                sh.save();
                                cx.notify()
                            },
                        ))),
                );
        }
        Some(card)
    }
}
