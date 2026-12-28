use super::*;
fn plan(files: &[&Path], format: Format) -> Plan {
    Plan {
        files: files.iter().map(|p| p.to_path_buf()).collect(),
        destination: None,
        options: Options::new(format),
    }
}
fn one(p: &Plan) -> PathBuf {
    let r = p.run(&Job::default());
    assert!(
        r.errors.is_empty(),
        "{:?}: {:?}",
        p.options.format,
        r.errors
    );
    assert_eq!(r.saved.len(), 1);
    r.saved[0].clone()
}
#[test]
fn image_formats_preview_crop_and_keep_both() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("source.png");
    image::RgbaImage::new(100, 60).save(&input).unwrap();
    let original = fs::read(&input).unwrap();
    for &fmt in formats(Kind::Image) {
        let mut p = plan(&[&input], fmt);
        p.options.crop = Some((1, 1));
        p.options.max_edge = 32;
        let preview = p.preview(&Job::default()).unwrap();
        let path = one(&p);
        assert_eq!(preview.output, (32, 32, path.metadata().unwrap().len()));
        if fmt == Avif {
            assert_eq!(&fs::read(&path).unwrap()[4..12], b"ftypavif");
        } else {
            assert_eq!(image::image_dimensions(&path).unwrap(), (32, 32));
        }
        if fmt == Png {
            assert!(path.ends_with("source (1).png"));
        }
    }
    assert_eq!(fs::read(&input).unwrap(), original);
}
#[test]
fn batch_continues_after_errors_and_respects_cancellation() {
    let d = tempfile::tempdir().unwrap();
    let bad = d.path().join("bad.png");
    let input = d.path().join("sample.png");
    fs::write(&bad, "damaged").unwrap();
    image::RgbImage::new(8, 8).save(&input).unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut p = plan(&[&bad, &input, &input], Jpg);
    p.destination = Some(out.path().into());
    let job = Job::default();
    job.cancel();
    assert!(p.run(&job).cancelled);
    assert_eq!(out.path().read_dir().unwrap().count(), 0);
    let r = p.run(&Job::default());
    assert_eq!(r.errors.len(), 1);
    assert_eq!(
        r.saved,
        vec![
            out.path().join("sample.jpg"),
            out.path().join("sample (1).jpg")
        ]
    );
    assert_eq!(out.path().read_dir().unwrap().count(), 2);
}
#[test]
fn pdf_round_trip() {
    use lopdf::{Document, Stream, dictionary};
    let d = tempfile::tempdir().unwrap();
    let mut inputs = vec![];
    for v in [42, 77] {
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let content = doc.add_object(Stream::new(
            dictionary! {},
            format!("0 0 {v} {v} re f\n").repeat(500).into_bytes(),
        ));
        let page = doc.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"Contents"=>content});
        doc.objects.insert(pages,dictionary!{"Type"=>"Pages","Count"=>1,"Kids"=>vec![page.into()],"MediaBox"=>vec![0.into(),0.into(),100.into(),100.into()]}.into());
        let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        doc.trailer.set("Root", root);
        let path = d.path().join(format!("{v}.pdf"));
        doc.save(&path).unwrap();
        inputs.push(path);
    }
    let compressed = one(&plan(&[&inputs[0]], Compress));
    assert!(compressed.metadata().unwrap().len() < inputs[0].metadata().unwrap().len());
    let merged = one(&plan(&[&inputs[1], &compressed], Merge));
    assert_eq!(Document::load(&merged).unwrap().get_pages().len(), 2);
    let split = one(&plan(&[&merged], Split));
    for (i, v) in [(1, 77), (2, 42)] {
        let doc = Document::load(split.join(format!("Page {i:04}.pdf"))).unwrap();
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 1);
        assert!(
            doc.get_page_content(pages[&1])
                .unwrap()
                .starts_with(format!("0 0 {v}").as_bytes())
        );
    }
}
#[test]
#[cfg_attr(
    not(bundled_media),
    ignore = "Requires full FFmpeg with MP3, VP9 and Opus encoders"
)]
fn media_formats() {
    use std::process::Command;
    let tools = crate::media_tools::Tools::new().unwrap();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("sample clip.mp4");
    assert!(
        Command::new(tools.path("ffmpeg").unwrap())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=160x90:r=24",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
                "-t",
                "1",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac"
            ])
            .arg(&input)
            .status()
            .unwrap()
            .success()
    );
    for &fmt in formats(Kind::Video) {
        let mut p = plan(&[&input], fmt);
        if fmt.video() {
            p.options.target_mib = 1;
            p.options.max_edge = 120;
        }
        let output = one(&p);
        if fmt == Gif {
            assert_eq!(image::image_dimensions(&output).unwrap(), (160, 90));
            continue;
        }
        let result = Command::new(tools.path("ffprobe").unwrap())
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,codec_name,width",
                "-of",
                "csv=p=0",
            ])
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success());
        let streams = String::from_utf8(result.stdout).unwrap();
        if fmt == Mp3 {
            assert!(streams.contains("mp3"));
        }
        if fmt == Webm {
            assert!(streams.contains("vp9") && streams.contains("opus"));
        }
        assert_eq!(streams.contains("audio"), fmt != Gif);
        assert_eq!(streams.contains("video"), !fmt.audio());
        if fmt.video() {
            assert!(streams.contains("120"));
        }
        if fmt.audio() {
            one(&plan(&[&output], Flac));
        }
    }
}
