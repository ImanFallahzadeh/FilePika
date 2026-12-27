use super::*;
use std::fs;

fn localhost() -> Network {
    Network {
        ip: Ipv4Addr::LOCALHOST,
        mask: Ipv4Addr::new(255, 0, 0, 0),
    }
}

#[test]
fn mobile_link_download_resume_and_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes & copy.txt");
    fs::write(&path, b"0123456789").unwrap();
    let session = start(std::slice::from_ref(&path), localhost(), Arc::default()).unwrap();
    fs::write(&path, b"changed").unwrap();
    let agent = session.peer.agent();
    let qr = image::imageops::grayscale(&qr(&session.url).unwrap());
    let mut decoder = quircs::Quirc::default();
    let decoded = decoder
        .identify(qr.width() as usize, qr.height() as usize, &qr)
        .next()
        .unwrap()
        .unwrap()
        .decode()
        .unwrap();
    let link = String::from_utf8(decoded.payload).unwrap();
    assert_eq!(link, session.url);
    let mut landing = agent.get(&link).call().unwrap();
    assert!(
        landing
            .body_mut()
            .read_to_string()
            .unwrap()
            .contains("notes &amp; copy.txt")
    );
    let url = format!("{}download", session.url);
    let mut bytes = agent.get(&url).header("Range", "bytes=3-6").call().unwrap();
    assert_eq!(bytes.status(), 206);
    assert_eq!(bytes.headers()["content-range"], "bytes 3-6/10");
    assert_eq!(bytes.body_mut().read_to_vec().unwrap(), b"3456");
    assert!(matches!(
        agent.get(&url).header("Range", "bytes=11-").call(),
        Err(ureq::Error::StatusCode(416))
    ));
    assert!(matches!(
        agent
            .get(format!("https://{}/unknown", session.peer.address))
            .call(),
        Err(ureq::Error::StatusCode(404))
    ));
    let mut full = agent.get(&url).call().unwrap();
    assert_eq!(full.body_mut().read_to_vec().unwrap(), b"0123456789");
    assert_eq!(qr.width(), qr.height());
    assert!(qr.width() > 200);
    drop(session);
    std::thread::sleep(Duration::from_millis(180));
    assert!(agent.get(&url).call().is_err());
}

#[test]
#[ignore = "Requires multicast on the loopback adapter"]
fn discover_and_receive_on_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local-test.txt");
    fs::write(&path, b"hello").unwrap();
    let session = start(&[path], localhost(), Arc::default()).unwrap();
    let mut discovery = Discovery::start(localhost()).unwrap();
    let _advert = nearby::advertise(&session.peer).unwrap();
    for _ in 0..100 {
        discovery.poll();
        if let Some(peer) = discovery.peers.iter().find(|peer| peer.id() == session.id) {
            let receive = tempfile::tempdir().unwrap();
            let saved = peer
                .receive(session.pin(), receive.path(), &Job::default())
                .unwrap();
            assert_eq!(fs::read(saved).unwrap(), b"hello");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("No matching announcement on loopback");
}

#[test]
fn desktop_pairing_zip_and_no_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Photos");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("pic.jpg"), b"first").unwrap();
    let file = dir.path().join("second.txt");
    fs::write(&file, b"second").unwrap();
    let session = start(&[folder, file], localhost(), Arc::default()).unwrap();
    let receive = tempfile::tempdir().unwrap();
    let get = |code| session.peer.receive(code, receive.path(), &Job::default());
    let wrong = if session.pin() == "00000000" {
        "11111111"
    } else {
        "00000000"
    };
    assert!(get(wrong).unwrap_err().to_string().contains("Incorrect"));
    let saved = get(session.pin()).unwrap();
    assert_eq!(saved, receive.path().join("FilePika Share.zip"));
    let mut zip = zip::ZipArchive::new(File::open(saved).unwrap()).unwrap();
    assert_eq!(zip.by_name("Photos/pic.jpg").unwrap().size(), 5);
    assert_eq!(zip.by_name("second.txt").unwrap().size(), 6);
    assert!(
        get(session.pin())
            .unwrap_err()
            .to_string()
            .contains("already exists")
    );
    assert_eq!(fs::read_dir(receive.path()).unwrap().count(), 1);
    for _ in 0..4 {
        assert!(get(wrong).is_err());
    }
    assert_eq!(session.pin(), "Locked");
}

#[test]
fn only_same_subnet_and_selected_content() {
    let net = Network {
        ip: Ipv4Addr::new(192, 168, 1, 2),
        mask: Ipv4Addr::new(255, 255, 255, 0),
    };
    assert!(net.contains(Ipv4Addr::new(192, 168, 1, 12)));
    assert!(!net.contains(Ipv4Addr::new(192, 168, 3, 12)));
    assert!(snapshot(&[], &Job::default()).is_err());
    let job = Job::default();
    job.cancel();
    assert!(snapshot(&[PathBuf::from("never")], &job).is_err());
}
