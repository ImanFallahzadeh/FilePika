use super::*;
use lopdf::{Document, Stream, dictionary};
use std::io::Write;

fn sample_pdf(stream: &[u8], mut resources: lopdf::Dictionary) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    if let Some(image) = resources.remove(b"Scan") {
        let id = doc.add_object(image);
        resources.set("XObject", dictionary! {"Scan"=>id});
    }
    let pages = doc.new_object_id();
    let contents = doc.add_object(Stream::new(dictionary! {}, stream.to_vec()));
    let page = doc.add_object(dictionary! {
        "Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),320.into(),80.into()],
        "Resources"=>resources,"Contents"=>contents
    });
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", catalog);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn text_pdf() -> Vec<u8> {
    sample_pdf(
        b"BT /F1 24 Tf 30 32 Td (Document search) Tj ET",
        dictionary! {
            "Font"=>dictionary!{"F1"=>dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"}}
        },
    )
}
#[test]
fn pdf_text_uses_no_ocr() {
    let mut reader = Extractor::default();
    assert!(
        reader
            .pdf(text_pdf(), &Control::default())
            .unwrap()
            .contains("Document search")
    );
    assert!(reader.engine.is_none());
}

#[test]
fn office_documents() {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, xml) in [
        (
            "word/document.xml",
            "<doc><p><r><t>Note</t></r><r><t>book</t></r></p><p><t>Chapter</t></p></doc>",
        ),
        (
            "xl/sharedStrings.xml",
            "<sst><si><t>Invoice</t></si><si><t>Unused</t></si></sst>",
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<row><c t="s"><v>0</v></c><c t="inlineStr"><is><t>July</t></is></c><c><v>17</v></c></row>"#,
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let c = Control::default();
    assert_eq!(
        office::read(bytes.clone(), false, &c).unwrap().trim(),
        "Notebook Chapter"
    );
    assert_eq!(
        office::read(bytes, true, &c).unwrap().trim(),
        "Invoice July 17"
    );
}
#[cfg(bundled_ocr)]
#[test]
fn offline_image_and_scanned_pdf() {
    use hayro::{PixmapSettings, RenderCache, hayro_syntax::Pdf, render};
    let pdf = Pdf::new(text_pdf()).unwrap();
    let bitmap = render(
        &pdf.pages()[0],
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &PixmapSettings {
            x_scale: 3.,
            y_scale: 3.,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let gray = GrayImage::from_raw(
        bitmap.width().into(),
        bitmap.height().into(),
        bitmap
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect(),
    )
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("photo.png");
    gray.save(&path).unwrap();
    let mut e = Extractor::default();
    let control = Control::default();
    let text = e.extract(&path, &control).unwrap();
    assert!(text.to_lowercase().contains("search"), "OCR: {text:?}");
    let image = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>gray.width(),"Height"=>gray.height(),"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},
        gray.into_raw(),
    );
    let scanned = sample_pdf(
        b"q 320 0 0 80 0 0 cm /Scan Do Q",
        dictionary! {"Scan"=>image},
    );
    let text = e.pdf(scanned, &control).unwrap();
    assert!(
        text.to_lowercase().contains("search"),
        "scanned PDF: {text:?}"
    );
}
