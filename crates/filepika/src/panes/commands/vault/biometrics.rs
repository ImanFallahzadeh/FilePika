use super::*;
use filepika_core::operations::vault::UnlockTicket;
use std::time::SystemTime;

const LIFETIME: Duration = Duration::from_secs(30 * 60);
#[cfg(windows)]
const NAME: &str = "Windows Hello";
#[cfg(target_os = "macos")]
const NAME: &str = "Touch ID";

pub(in crate::panes::commands) struct QuickUnlock {
    ticket: Arc<UnlockTicket>,
    since: SystemTime,
    _expiration: Task<()>,
}
impl QuickUnlock {
    pub(super) fn matches(&self, path: &std::path::Path) -> bool {
        self.ticket.path() == path && self.since.elapsed().is_ok_and(|age| age < LIFETIME)
    }
    pub(super) fn stale_for(&self, v: &Vault) -> bool {
        self.ticket.path() == v.path() && !self.ticket.matches(v)
    }
    fn new(vault: &Vault, cx: &mut Context<Workspace>) -> Self {
        let since = SystemTime::now();
        let expiration = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIFETIME).await;
            let _ = this.update(cx, |s, cx| {
                if s.ops
                    .quick_unlock
                    .as_ref()
                    .is_some_and(|q| q.since == since)
                {
                    s.ops.quick_unlock = None;
                    cx.notify();
                }
            });
        });
        Self {
            ticket: Arc::new(vault.ticket()),
            since,
            _expiration: expiration,
        }
    }
    pub(super) fn refresh(slot: &mut Option<Self>, v: &Vault, changed_password: bool) {
        if let Some(q) = slot
            && q.ticket.path() == v.path()
        {
            if changed_password || !q.matches(v.path()) {
                *slot = None
            } else {
                q.ticket = Arc::new(v.ticket());
            }
        }
    }
}

#[cfg(windows)]
fn verify(window: &Window, enroll: bool, cx: &mut Context<Workspace>) -> Task<bool> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::{
        Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier},
        Win32::{Foundation::HWND, System::WinRT::IUserConsentVerifierInterop},
        core::{HSTRING, factory},
    };
    use windows_future::IAsyncOperation;
    let request = (|| {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>().ok()?;
        let reason = HSTRING::from(if enroll {
            "Enable quick unlock for this FilePika vault"
        } else {
            "Unlock this FilePika vault"
        });
        // SAFETY: the HWND comes from the current live GPUI window on its UI thread.
        unsafe {
            interop.RequestVerificationForWindowAsync::<IAsyncOperation<UserConsentVerificationResult>>(
                HWND(handle.hwnd.get() as *mut _), &reason
            )
        }.ok()
    })();
    cx.spawn(async move |_, _| {
        let Some(request) = request else { return false };
        matches!(request.await, Ok(UserConsentVerificationResult::Verified))
    })
}

#[cfg(target_os = "macos")]
fn verify(_: &Window, enroll: bool, cx: &mut Context<Workspace>) -> Task<bool> {
    unsafe extern "C" {
        fn filepika_touch_id(enroll: i32) -> i32;
    }
    cx.background_spawn(async move {
        // SAFETY: the native bridge takes one int, retains no Rust references and
        // waits on a background thread with its own autorelease pool.
        unsafe { filepika_touch_id(i32::from(enroll)) == 1 }
    })
}

impl Workspace {
    fn verify_vault(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.ops.vault.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        let enroll = p.page == Page::Browse && p.vault.is_some();
        if !enroll && p.page != Page::Unlock {
            return;
        }
        p.clear_fields();
        p.last = Instant::now();
        p.error = false;
        p.message = format!("Waiting for {NAME}…");
        let job = Arc::new(Control::default());
        p.job = Some(job.clone());
        let request = verify(window, enroll, cx);
        cx.spawn(async move |this, cx| {
            let verified = request.await;
            let _ = this.update(cx, |s, cx| {
                s.finish_verification(verified, enroll, &job, cx)
            });
        })
        .detach();
        cx.notify();
    }
    fn finish_verification(
        &mut self,
        verified: bool,
        enroll: bool,
        job: &Arc<Control>,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self
            .ops
            .vault
            .as_mut()
            .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, job)))
        else {
            return;
        };
        p.job = None;
        cx.notify();
        if !verified || p.expired(Instant::now()) {
            p.fail(format!(
                "{NAME} unavailable or cancelled. Use the passphrase instead."
            ));
            return;
        }
        if enroll {
            self.ops.quick_unlock = Some(QuickUnlock::new(p.vault.as_ref().unwrap(), cx));
            p.message = format!("{NAME} enabled for 30 minutes in this window.");
        } else if let Some(q) = self
            .ops
            .quick_unlock
            .as_ref()
            .filter(|q| q.matches(&p.base))
        {
            self.run_vault(Work::Resume(q.ticket.clone()), cx)
        } else {
            p.fail("Quick unlock expired. Enter the passphrase.");
        }
    }
}

impl Panel {
    pub(super) fn biometric_controls(
        &self,
        card: Div,
        quick: Option<&QuickUnlock>,
        t: Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        if self.job.is_some() || !matches!(self.page, Page::Unlock | Page::Browse) {
            return card;
        }
        let enrolled = quick.is_some_and(|q| {
            q.matches(
                self.vault
                    .as_ref()
                    .map_or(self.base.as_path(), |v| v.path()),
            )
        });
        let enroll = self.page == Page::Browse;
        if !enrolled && !enroll {
            return card;
        }
        let mut row = div().flex().items_center().gap_2();
        if !enroll || !enrolled {
            row = row.child(
                button("vault-auth", NAME, t)
                    .bg(rgb(t.active))
                    .on_click(cx.listener(|s, _, w, cx| s.verify_vault(w, cx))),
            );
        }
        if enrolled {
            row = row.child(button("vault-forget", "Forget quick unlock", t).on_click(
                cx.listener(|s, _, _, cx| {
                    s.ops.quick_unlock = None;
                    if let Some(p) = &mut s.ops.vault {
                        p.message = "Quick unlock disabled.".into();
                        p.error = false
                    }
                    cx.notify();
                }),
            ));
        }
        card.child(row).child(div().text_xs().text_color(rgb(t.muted)).child(if enrolled{
            format!("{NAME} quick unlock is active for this vault in this window.")
        }else{
            format!("Enable {NAME} to keep the unlock secret in memory for 30 minutes, even when locked. Only one vault per window.")
        }))
    }
}
#[cfg(test)]
mod tests {
    use super::{
        Arc, Control, Duration, LIFETIME, Page, QuickUnlock, SystemTime, Vault, Workspace,
        Zeroizing,
    };
    use gpui::{Modifiers, TestAppContext};
    #[gpui::test]
    fn quick_unlock_requires_matching_verified_request(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.fpvault");
        let v = Vault::create(
            path.clone(),
            Zeroizing::new("a test passphrase".to_owned()),
            &[],
            &Control::default(),
        )
        .unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.vault_from(Some(path.clone()), cx);
            let panel = s.ops.vault.as_mut().unwrap();
            panel.vault = Some(v);
            panel.change(Page::Browse);
            let request = Arc::new(Control::default());
            panel.job = Some(request.clone());
            s.finish_verification(true, true, &Arc::default(), cx);
            assert!(s.ops.quick_unlock.is_none());
            s.finish_verification(false, true, &request, cx);
            assert!(s.ops.quick_unlock.is_none());
            s.ops.vault.as_mut().unwrap().job = Some(request.clone());
            s.finish_verification(true, true, &request, cx);
            let q = s.ops.quick_unlock.as_mut().unwrap();
            assert!(q.matches(&path));
            assert!(!q.matches(tmp.path()));
            q.since = SystemTime::now() - LIFETIME - Duration::from_secs(1);
            assert!(!q.matches(&path));
            q.since = SystemTime::now();
            s.ops.vault = None;
            s.vault_from(Some(path.clone()), cx);
            s.ops.vault.as_mut().unwrap().job = Some(request.clone());
            s.finish_verification(false, false, &request, cx);
            assert!(s.ops.vault.as_ref().unwrap().vault.is_none());
            s.ops.vault.as_mut().unwrap().job = Some(request.clone());
            s.finish_verification(true, false, &request, cx);
        });
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.vault.as_ref().unwrap().vault.is_some())
        });
        let point = cx.debug_bounds("vault-forget").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            assert!(s.ops.quick_unlock.is_none());
            let v = s.ops.vault.as_ref().unwrap().vault.as_ref().unwrap();
            let mut slot = Some(QuickUnlock::new(v, cx));
            QuickUnlock::refresh(&mut slot, v, true);
            assert!(slot.is_none());
        });
    }
}
