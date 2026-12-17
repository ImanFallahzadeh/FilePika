// GPUI 0.3 promotes external drags on Wayland but not on X11. Use a separate
// X connection for an XDND copy source. Never change the CLIPBOARD selection.
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::{Event, xproto::*},
    wrapper::ConnectionExt as _,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
static GENERATION: AtomicUsize = AtomicUsize::new(0);
pub fn cancel() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndAware, XdndSelection, XdndEnter, XdndLeave, XdndPosition,
        XdndStatus, XdndDrop, XdndFinished, XdndActionCopy, TARGETS,
        URI_LIST:b"text/uri-list",
    }
}

pub fn drag_out(paths: Vec<PathBuf>) -> std::io::Result<()> {
    let id = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::Builder::new()
        .name("FilePika XDND".into())
        .spawn(move || {
            if let Err(e) = run(paths, id) {
                eprintln!("XDND failed: {e}");
            }
        })?;
    Ok(())
}

fn run(paths: Vec<PathBuf>, id: usize) -> Result<()> {
    let mut uris = String::new();
    for path in paths {
        let url = url::Url::from_file_path(path).map_err(|_| "Invalid file URL")?;
        uris.push_str(url.as_str());
        uris.push_str("\r\n");
    }
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let atoms = Atoms::new(&conn)?.reply()?;
    let source = conn.generate_id()?;
    conn.create_window(
        0,
        source,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )?
    .check()?;
    conn.set_selection_owner(source, atoms.XdndSelection, CURRENT_TIME)?
        .check()?;
    let send = |to: Window, kind: Atom, fields: [u32; 5]| -> Result<()> {
        let event = ClientMessageEvent::new(32, to, kind, fields);
        conn.send_event(false, to, EventMask::NO_EVENT, event)?;
        conn.flush()?;
        Ok(())
    };
    let mut target = NONE;
    let mut accepted = false;
    let mut last = None;
    let mut dropped = false;
    let mut deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline && GENERATION.load(Ordering::Relaxed) == id {
        while let Some(event) = conn.poll_for_event()? {
            match event {
                Event::SelectionClear(_) => return Ok(()),
                Event::ClientMessage(msg) if msg.data.as_data32()[0] == target => {
                    let data = msg.data.as_data32();
                    if msg.type_ == atoms.XdndStatus {
                        accepted = data[1] & 1 != 0 && data[4] == atoms.XdndActionCopy;
                    } else if msg.type_ == atoms.XdndFinished && dropped {
                        return Ok(());
                    }
                }
                Event::SelectionRequest(req) if req.selection == atoms.XdndSelection => {
                    let mut property = if req.property == NONE {
                        req.target
                    } else {
                        req.property
                    };
                    if req.target == atoms.TARGETS {
                        conn.change_property32(
                            PropMode::REPLACE,
                            req.requestor,
                            property,
                            AtomEnum::ATOM,
                            &[atoms.TARGETS, atoms.URI_LIST],
                        )?;
                    } else if req.target == atoms.URI_LIST {
                        conn.change_property8(
                            PropMode::REPLACE,
                            req.requestor,
                            property,
                            atoms.URI_LIST,
                            uris.as_bytes(),
                        )?;
                    } else {
                        property = NONE
                    }
                    let reply = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: req.time,
                        requestor: req.requestor,
                        selection: req.selection,
                        target: req.target,
                        property,
                    };
                    conn.send_event(false, req.requestor, EventMask::NO_EVENT, reply)?;
                    conn.flush()?;
                }
                _ => (),
            }
        }
        std::thread::sleep(Duration::from_millis(16));
        if dropped {
            continue;
        }
        let pointer = conn.query_pointer(root)?.reply()?;
        let mut child = pointer.child;
        let mut next = NONE;
        let mut version = 0;
        // Descend through the window manager's decoration to the aware client.
        while child != NONE {
            let prop = conn
                .get_property(false, child, atoms.XdndAware, AtomEnum::ANY, 0, 1)?
                .reply()?;
            if let Some(v) = prop.value32().and_then(|mut values| values.next())
                && v >= 3
            {
                next = child;
                version = v.min(5);
                break;
            }
            child = conn.query_pointer(child)?.reply()?.child;
        }
        if target != next {
            if target != NONE {
                send(target, atoms.XdndLeave, [source, 0, 0, 0, 0])?;
            }
            target = next;
            accepted = false;
            last = None;
            if target != NONE {
                send(
                    target,
                    atoms.XdndEnter,
                    [source, version << 24, atoms.URI_LIST, 0, 0],
                )?;
            }
        }
        if !pointer.mask.contains(KeyButMask::BUTTON1) {
            if target == NONE || !accepted {
                break;
            }
            send(target, atoms.XdndDrop, [source, 0, CURRENT_TIME, 0, 0])?;
            dropped = true;
            deadline = Instant::now() + Duration::from_secs(8);
            continue;
        }
        let xy = (pointer.root_x as u16 as u32) << 16 | pointer.root_y as u16 as u32;
        if target != NONE && last != Some(xy) {
            send(
                target,
                atoms.XdndPosition,
                [source, 0, xy, CURRENT_TIME, atoms.XdndActionCopy],
            )?;
            last = Some(xy);
        }
    }
    if target != NONE && !dropped {
        send(target, atoms.XdndLeave, [source, 0, 0, 0, 0])?;
    }
    Ok(())
}
