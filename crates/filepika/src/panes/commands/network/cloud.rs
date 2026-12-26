use super::*;

pub(super) struct Cloud {
    pub(super) provider: Provider,
    pub(super) accounts: Vec<Account>,
    pub(super) connected: String,
}

impl Workspace {
    pub(in crate::panes::commands) fn open_cloud(&mut self, cx: &mut Context<Self>) {
        if self.ops.network.is_none() {
            self.open_network(cx);
        }
        let Some(p) = &mut self.ops.network else {
            return;
        };
        if p.busy.is_some() || p.session.is_some() {
            return;
        }
        if p.cloud.is_none() {
            p.select(None);
            p.cloud = Some(Cloud {
                provider: Provider::GoogleDrive,
                accounts: vec![],
                connected: String::new(),
            });
        }
        self.request(Request::Discover, cx);
    }
}

impl Cloud {
    pub(super) fn providers(&self, t: Palette, busy: bool, cx: &mut Context<Workspace>) -> Div {
        let mut row = div().flex().gap_1();
        for provider in Provider::ALL {
            row = row.child(
                button(provider.label(), provider.label(), t)
                    .when(self.provider == provider, |b| {
                        b.bg(rgb(t.surface)).text_color(rgb(t.accent))
                    })
                    .when(!busy, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| {
                            let Some(p) = &mut s.ops.network else { return };
                            if let Some(cloud) = &mut p.cloud
                                && cloud.provider != provider
                            {
                                cloud.provider = provider;
                                p.inputs[0] = field(String::new());
                                p.focus = 0;
                                if !p.error {
                                    p.message.clear();
                                }
                                cx.notify();
                            }
                        }))
                    }),
            );
        }
        row
    }

    pub(super) fn profiles(&self, t: Palette, busy: bool, cx: &mut Context<Workspace>) -> Div {
        let mut list = div()
            .id("cloud-profiles")
            .h(px(116.))
            .overflow_y_scroll()
            .bg(rgb(t.rail))
            .rounded_md()
            .p_1();
        let mut empty = true;
        for (i, account) in self
            .accounts
            .iter()
            .filter(|a| a.provider() == self.provider)
            .cloned()
            .enumerate()
        {
            empty = false;
            list = list.child(
                div()
                    .id(("cloud-account", i))
                    .debug_selector(move || format!("cloud-account-{i}"))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(account.name().to_owned()),
                    )
                    .child(div().text_color(rgb(t.accent)).child("Connect  ›"))
                    .when(!busy, |row| {
                        row.cursor_pointer()
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.request(Request::Cloud(account.clone()), cx)
                            }))
                    }),
            );
        }
        if empty && !busy {
            list=list.child(div().p_2().text_color(rgb(t.muted))
                .child(format!("No {} profiles found. In rclone config, create a new remote of type “{}”, finish setup, then refresh profiles.",self.provider.label(),self.provider.backend())));
        }
        div().flex().flex_col().gap_2().child(list)
            .child(div().flex().gap_1().items_center()
                .child(button("cloud-config","Set up accounts",t).bg(rgb(t.surface))
                    .when(!busy,|b|b.on_click(cx.listener(|s,_,_,cx|{
                        let Some(p)=&mut s.ops.network else{return};
                        match configure(s.ops.rclone.clone()){
                            Ok(())=>{p.error=false;p.message="Finish rclone config in the terminal, then click Refresh profiles.".into();}
                            Err(e)=>{p.error=true;p.message=e.to_string();}
                        }
                        cx.notify();
                    }))))
                .child(button("cloud-refresh","Refresh profiles",t)
                    .when(!busy,|b|b.on_click(cx.listener(|s,_,_,cx|s.request(Request::Discover,cx)))))
                .child(button("cloud-help","Setup guide",t).on_click(cx.listener(|_,_,_,cx|cx.open_url("https://rclone.org/docs/")))))
    }
}

// Keep interactive OAuth and access-key prompts outside the FilePika process.
fn configure(tool: crate::rclone::Tool) -> io::Result<()> {
    use std::process::Command;
    let exe = tool.executable()?;
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(exe);
        cmd.arg("config").creation_flags(0x10);
        cmd
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let terminal = [
            "/usr/bin/x-terminal-emulator",
            "/usr/bin/gnome-terminal",
            "/usr/bin/konsole",
            "/usr/bin/xterm",
        ]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .ok_or_else(|| {
            io::Error::other("Run rclone config in a terminal, then refresh profiles.")
        })?;
        let mut cmd = Command::new(terminal);
        cmd.arg(if terminal.ends_with("gnome-terminal") {
            "--"
        } else {
            "-e"
        })
        .arg(exe)
        .arg("config");
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = Command::new("/usr/bin/osascript");
        cmd.args(["-e","on run argv","-e",r#"tell application "Terminal" to do script (quoted form of (item 1 of argv) & " config")"#,"-e","end run"]).arg(exe);
        cmd
    };
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("RCLONE_")
        {
            command.env_remove(key);
        }
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(tool);
    });
    Ok(())
}
