use super::*;
use crate::storage::{
    self, Trace, Volume,
    benchmark::{self, Job, Rate, Report},
    health,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default, Clone, Copy, PartialEq)]
enum Page {
    #[default]
    Activity,
    Health,
    Benchmark,
    History,
}

#[derive(Default)]
pub(super) struct Panel {
    page: Page,
    folder: Option<PathBuf>,
    selected: Option<PathBuf>,
    volumes: Vec<Volume>,
    traces: HashMap<PathBuf, Trace>,
    scan: Option<health::Scan>,
    history: Vec<Report>,
    history_error: Option<String>,
    size: usize,
    direct: bool,
    job: Option<Arc<Job>>,
    message: String,
    result: Option<Report>,
    tasks: Vec<Task<()>>,
    picker: Option<Task<()>>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel();
        }
    }
}
impl Workspace {
    pub(in crate::panes) fn open_storage(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let folder = self.panes[self.active]
            .read(cx)
            .current()
            .history
            .current()
            .to_owned();
        let mut panel = Panel::default();
        panel.folder = archive_source(&folder, cx).is_none().then_some(folder);
        panel.size = 64;
        panel.direct = true;
        if !cfg!(test) {
            if !cx.global::<Settings>().private {
                match benchmark::history() {
                    Ok(h) => panel.history = h,
                    Err(e) => panel.history_error = Some(e.to_string()),
                }
            }
            panel.tasks.push(cx.spawn(async move |this, cx| {
                loop {
                    let volumes = cx.background_spawn(async { storage::volumes() }).await;
                    if this
                        .update(cx, |s, cx| {
                            if let Some(p) = &mut s.ops.storage {
                                p.sample(volumes);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
            }));
            panel.tasks.push(cx.spawn(async move |this, cx| {
                loop {
                    let scan = cx.background_spawn(async { health::scan() }).await;
                    if this
                        .update(cx, |s, cx| {
                            if let Some(p) = &mut s.ops.storage {
                                p.scan = Some(scan);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                }
            }));
        }
        self.ops.storage = Some(panel);
        cx.notify();
    }
    pub(super) fn close_storage(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.ops.storage
            && let Some(job) = &p.job
        {
            job.cancel();
            p.message = "Cancelling after the current operation…".into();
        } else {
            self.ops.storage = None;
        }
        cx.notify();
    }
    fn benchmark_folder(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Benchmark here".into()),
        });
        let task = cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                let _ = this.update(cx, |s, cx| {
                    if let Some(p) = &mut s.ops.storage
                        && p.job.is_none()
                    {
                        p.folder = paths.into_iter().next();
                        p.selected = None;
                        p.reset();
                        cx.notify();
                    }
                });
            }
        });
        if let Some(p) = &mut self.ops.storage {
            p.picker = Some(task);
        }
    }
    fn benchmark(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.storage else {
            return;
        };
        let Some(folder) = p.folder.clone() else {
            return;
        };
        if p.job.is_some() {
            return;
        }
        let (size, direct) = (p.size, p.direct);
        let job = Arc::new(Job::default());
        p.reset();
        p.job = Some(job.clone());
        let work = cx.background_spawn(async move { job.run(&folder, size, direct) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.storage else { return };
                p.job = None;
                match result {
                    Ok(report) => {
                        if !cx.global::<Settings>().private && p.history_error.is_none() {
                            p.history.insert(0, report.clone());
                            p.history.truncate(20);
                            if let Err(e) = benchmark::save(&p.history) {
                                p.history_error = Some(e.to_string());
                            }
                        }
                        p.message = "Completed".into();
                        p.result = Some(report);
                    }
                    Err(e) => p.message = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
fn bar(n: f32, color: u32, t: Palette) -> Div {
    div().h(px(6.)).rounded_md().bg(rgb(t.line)).child(
        div()
            .h_full()
            .rounded_md()
            .w(relative(n.clamp(0., 1.)))
            .bg(rgb(color)),
    )
}
fn section(t: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_lg()
        .bg(rgb(t.surface))
        .flex_shrink_0()
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn title(label: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}
fn hint(label: impl Into<SharedString>, t: Palette) -> Div {
    div().text_sm().text_color(rgb(t.muted)).child(label.into())
}
fn table(rates: &[Rate; 4], t: Palette) -> Div {
    let line = |a: &str, b: String, c: String, d: String| {
        row()
            .child(title(a.to_owned()))
            .children([b, c, d].map(|x| div().w(px(130.)).text_right().child(x)))
    };
    section(t)
        .child(
            line(
                "Operation",
                "MiB/s".into(),
                "IOPS".into(),
                "Avg ms/op".into(),
            )
            .text_color(rgb(t.muted)),
        )
        .children(benchmark::PHASES.iter().zip(rates).map(|(name, r)| {
            if r.iops == 0. {
                line(name, "–".into(), "–".into(), "–".into())
            } else {
                line(
                    name,
                    format!("{:.2}", r.mib),
                    format!("{:.0}", r.iops),
                    format!("{:.4}", r.latency_ms),
                )
            }
        }))
}
impl Panel {
    fn reset(&mut self) {
        self.message.clear();
        self.result = None;
    }
    fn sample(&mut self, volumes: Vec<Volume>) {
        let now = Instant::now();
        self.traces
            .retain(|path, _| volumes.iter().any(|v| &v.path == path));
        for d in &volumes {
            self.traces
                .entry(d.path.clone())
                .or_default()
                .sample(d, now);
        }
        self.volumes = volumes;
    }
    fn activity(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let current = self
            .volumes
            .iter()
            .find(|d| Some(&d.path) == self.selected.as_ref())
            .or_else(|| {
                self.folder
                    .as_ref()
                    .and_then(|f| storage::containing(&self.volumes, f))
            })
            .or(self.volumes.first());
        let Some(current) = current else {
            return section(t).child("Waiting for mounted volumes…");
        };
        let trace = &self.traces[&current.path];
        let mut area = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title(current.label.clone()));
        if trace.points.is_empty() {
            area = area.child(hint(
                "Waiting for I/O counters. Some drives do not expose activity.",
                t,
            ));
        } else {
            for (i, label, color) in [(0, "Read", t.blue), (1, "Write", t.mint)] {
                let peak = trace.points.iter().map(|x| x[i]).fold(0., f64::max);
                let latest = trace.points.back().unwrap()[i];
                let chart = div().flex().items_end().h(px(76.)).gap(px(2.)).children(
                    (0..storage::SAMPLES).rev().map(|k| {
                        let n = trace.points.iter().rev().nth(k).map_or(0., |x| x[i]);
                        div()
                            .flex_1()
                            .h(relative((n / peak.max(0.001)) as f32))
                            .bg(rgb(color))
                    }),
                );
                area = area.child(
                    section(t)
                        .child(
                            row()
                                .child(
                                    title(format!("{label}    {latest:.2} MiB/s"))
                                        .text_color(rgb(color)),
                                )
                                .child(hint(format!("Peak {peak:.2} MiB/s"), t)),
                        )
                        .child(chart),
                );
            }
        }
        area.child(hint(
            "Last 60 samples · OS counters may be shared across volumes.",
            t,
        ))
        .children(self.volumes.iter().enumerate().map(|(i, d)| {
            let path = d.path.clone();
            let used = 1. - d.free as f32 / d.total as f32;
            section(t)
                .id(("volume", i))
                .cursor_pointer()
                .hover(move |x| x.bg(rgb(t.hover)))
                .when(current.path == d.path, |x| x.bg(rgb(t.active)))
                .child(row().child(title(d.label.clone())).child(format!(
                    "{:.1} GiB free of {:.1} GiB{}",
                    d.free as f64 / 1073741824.,
                    d.total as f64 / 1073741824.,
                    if d.read_only { " · Read only" } else { "" }
                )))
                .child(bar(used, if used >= 0.9 { t.error } else { t.blue }, t))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.storage {
                        p.selected = Some(path.clone());
                        cx.notify();
                    }
                }))
        }))
    }
    fn health(&self, t: Palette) -> Div {
        let Some(scan) = &self.scan else {
            return section(t).child("Reading drive health…");
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(hint(
                "Physical device reports · Refreshed every minute while open",
                t,
            ))
            .when(scan.devices.is_empty(), |x| {
                x.child("No hardware reports available.")
            })
            .children(scan.devices.iter().map(|d| {
                section(t)
                    .child(
                        row()
                            .child(title(d.name.clone()))
                            .child(hint(d.source.clone(), t)),
                    )
                    .child(
                        div()
                            .text_color(rgb(if d.warning { t.error } else { t.text }))
                            .child(format!(
                                "{}{}",
                                if d.warning { "Check drive · " } else { "" },
                                d.status
                            )),
                    )
                    .when(!d.metrics.is_empty(), |x| {
                        x.child(hint(d.metrics.join("   ·   "), t))
                    })
            }))
            .child(hint(scan.note.clone(), t))
    }

    fn bench(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut area = div().flex().flex_col().gap_2().child(
            section(t).child(hint("Temporary file location", t)).child(
                self.folder
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Choose a local folder".into()),
            ),
        );
        if let Some(job) = &self.job {
            let progress = job.progress.lock().unwrap().clone();
            area = area
                .child(title(format!(
                    "{}  ·  {:.0}%",
                    benchmark::PHASES[progress.phase],
                    progress.fraction * 100.
                )))
                .child(bar(progress.fraction, t.mint, t))
                .child(table(&progress.rates, t));
        } else {
            area=area.child(row()
 .child(button("bench-folder","Choose folder…",t).on_click(cx.listener(|s,_,_,cx|s.benchmark_folder(cx))))
 .children([("small","64 MiB",64),("medium","256 MiB",256),("large","1 GiB",1024)].map(|(id,label,size)|button(id,label,t).when(size==self.size,|b|b.bg(rgb(t.active))).on_click(cx.listener(move|s,_,_,cx|{if let Some(p)=&mut s.ops.storage{p.size=size;p.reset();cx.notify();}}))))
 .children([("direct","Direct",true),("buffered","Buffered",false)].map(|(id,label,direct)|button(id,label,t).when(direct==self.direct,|b|b.bg(rgb(t.active))).on_click(cx.listener(move|s,_,_,cx|{if let Some(p)=&mut s.ops.storage{p.direct=direct;p.reset();cx.notify();}})))))
 .child(hint(format!("Writes {} MiB in a temporary file · 1 MiB sequential and 4 KiB random operations",self.size+4),t))
 .child(hint(if self.direct{"Requests uncached I/O. Try Buffered if unsupported."}else{"Buffered results can reflect memory cache speed."},t))
 .when(self.folder.is_some(),|x|x.child(button("bench-start","Run benchmark",t).bg(rgb(t.active)).on_click(cx.listener(|s,_,_,cx|s.benchmark(cx)))));
            if let Some(r) = &self.result {
                area = area.child(table(&r.rates, t));
            }
        }
        area.child(self.message.clone())
    }
    fn history(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        if cx.global::<Settings>().private {
            return section(t).child("History is disabled in private mode.");
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row().child(title("Last 20 benchmarks")).child(
                button("bench-clear", "Clear history", t).on_click(cx.listener(|s, _, _, cx| {
                    if let Some(p) = &mut s.ops.storage {
                        match benchmark::save(&[]) {
                            Ok(()) => {
                                p.history.clear();
                                p.history_error = None;
                            }
                            Err(e) => p.history_error = Some(e.to_string()),
                        }
                        cx.notify();
                    }
                })),
            ))
            .when(self.history.is_empty(), |x| x.child("No saved benchmarks."))
            .children(self.history.iter().map(|r| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(hint(
                        format!(
                            "{}  ·  {}  ·  {} MiB  ·  {}",
                            r.date,
                            r.volume.display(),
                            r.size,
                            if r.direct { "Direct" } else { "Buffered" }
                        ),
                        t,
                    ))
                    .child(table(&r.rates, t))
            }))
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let warnings = self
            .scan
            .as_ref()
            .map_or(0, |scan| scan.devices.iter().filter(|d| d.warning).count());
        let header = row()
            .child(
                div()
                    .flex_1()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Storage Center"),
            )
            .when(self.job.is_none(), |row| {
                row.child(
                    button("storage-cleanup", "Smart Cleanup", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.close_storage(cx);
                            s.open_cleanup(cx);
                        },
                    )),
                )
            })
            .when(warnings > 0, |x| {
                x.child(
                    div()
                        .text_color(rgb(t.error))
                        .child(format!("Drive health alerts · {warnings}")),
                )
            })
            .child(
                button(
                    "storage-close",
                    if self.job.is_some() {
                        "Cancel benchmark"
                    } else {
                        "Close"
                    },
                    t,
                )
                .on_click(cx.listener(|s, _, _, cx| s.close_storage(cx))),
            );
        let tabs = row().children(
            [
                ("io", "Live I/O", Page::Activity),
                ("health", "Drive health", Page::Health),
                ("bench", "Benchmark", Page::Benchmark),
                ("history", "History", Page::History),
            ]
            .map(|(id, label, page)| {
                button(id, label, t)
                    .when(page == self.page, |b| b.bg(rgb(t.active)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.ops.storage {
                            p.page = page;
                            cx.notify();
                        }
                    }))
            }),
        );
        let content = match self.page {
            Page::Activity => self.activity(t, cx),
            Page::Health => self.health(t),
            Page::Benchmark => self.bench(t, cx),
            Page::History => self.history(t, cx),
        };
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
                    .w(px(740.))
                    .max_w(relative(0.96))
                    .max_h(relative(0.92))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(t.canvas))
                    .text_color(rgb(t.text))
                    .child(header.flex_shrink_0())
                    .child(tabs.flex_shrink_0())
                    .children(
                        self.history_error
                            .as_ref()
                            .map(|e| hint(format!("History unavailable · {e}"), t)),
                    )
                    .child(
                        div()
                            .id("storage-scroll")
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(content),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Page, Workspace};
    use gpui::TestAppContext;
    #[gpui::test]
    fn storage_shortcut(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dir.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-f9");
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            let p = s.ops.storage.as_mut().unwrap();
            assert_eq!(p.folder.as_deref(), Some(dir.path()));
            p.page = Page::Benchmark;
            p.job = Some(Arc::default());
            cx.notify();
        });
        cx.simulate_keystrokes("escape");
        ws.update(cx, |s, _| {
            let p = s.ops.storage.as_mut().unwrap();
            assert!(p.message.contains("Cancelling"));
            p.job = None;
        });
        cx.simulate_keystrokes("escape");
        ws.update(cx, |s, _| assert!(s.ops.storage.is_none()));
    }
}
