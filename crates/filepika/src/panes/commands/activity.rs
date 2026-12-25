use super::*;
use crate::library::Activity;

impl Workspace {
    pub(in crate::panes) fn open_activity(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        self.ops.activity = Some(field(String::new()));
        cx.notify();
    }

    pub(super) fn record_activity(
        &self,
        jobs: &[Step],
        done: &[usize],
        prefix: &str,
        cx: &mut Context<Self>,
    ) {
        if cx.global::<Settings>().private {
            return;
        }
        let time = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
        let lib = cx.global_mut::<Library>();
        let entries = done.iter().rev().take(200).map(|&i| {
            let step = &jobs[i];
            let (verb, source) = match step.operation() {
                Operation::Create { .. } => ("New folder", None),
                Operation::RemoveEmpty(path) => ("Remove folder", Some(path)),
                Operation::Trash(path) => ("Trash", Some(path)),
                Operation::Rename { source, .. } => ("Rename", Some(source)),
                Operation::Relocate { source, .. } => ("Move", Some(source)),
                Operation::Paste { source, mode, .. } => (
                    if *mode == Transfer::Copy {
                        "Copy"
                    } else {
                        "Move"
                    },
                    Some(source),
                ),
            };
            let detail = source
                .into_iter()
                .chain(step.destination().as_ref())
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(" → ");
            Activity {
                time: time.clone(),
                action: format!("{prefix}{verb}"),
                detail,
            }
        });
        lib.activity.splice(0..0, entries);
        lib.activity.truncate(200);
        lib.save();
    }

    pub(super) fn activity_card(&self, filter: &Prompt, t: Palette, cx: &mut Context<Self>) -> Div {
        let query = filter.text.to_lowercase();
        let mut list = div().id("history-items").h(px(268.)).overflow_y_scroll();
        let mut count = 0;
        for item in &cx.global::<Library>().activity {
            if !query.is_empty()
                && ![&item.action, &item.detail, &item.time]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&query))
            {
                continue;
            }
            count += 1;
            list = list.child(
                div()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(div().text_color(rgb(t.accent)).child(item.action.clone()))
                            .child(item.time.clone()),
                    )
                    .child(div().text_sm().child(item.detail.clone())),
            );
        }
        if count == 0 {
            list = list.child("No matching operations.");
        }
        let hint = if cx.global::<Settings>().private {
            "Recording is off in Browsing settings."
        } else {
            "Search by operation, date or path · Last 200 completed local operations"
        };
        let card = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(660.))
            .max_h(relative(0.95))
            .p_4()
            .bg(rgb(t.canvas))
            .rounded_xl()
            .shadow_lg()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("File History"),
            )
            .child(div().text_xs().text_color(rgb(t.muted)).child(hint))
            .child(filter.input(t))
            .child(list)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("clear-history", "Clear history", t).on_click(cx.listener(
                            |_, _, _, cx| {
                                let lib = cx.global_mut::<Library>();
                                lib.activity.clear();
                                lib.save();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("close-history", "Close", t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.ops.activity = None;
                                cx.notify();
                            })),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}
