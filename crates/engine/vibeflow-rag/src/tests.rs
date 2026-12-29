use super::*;
use std::io::Write;

/// The loaders of files need no credential.
async fn load(
    loader: &str,
    config: &Map<String, Value>,
    files: Vec<SourceFile>,
) -> Result<Vec<Document>, RagError> {
    super::load(loader, config, &Map::new(), files).await
}
async fn sources(
    loader: &str,
    id: &str,
    config: &Map<String, Value>,
    files: Vec<SourceFile>,
    pages: usize,
) -> Result<Vec<Source>, RagError> {
    super::sources(loader, id, config, &Map::new(), files, pages).await
}

fn c(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}
fn file(name: &str, data: impl Into<Vec<u8>>) -> Vec<SourceFile> {
    vec![SourceFile {
        name: name.into(),
        data: data.into(),
    }]
}
fn texts(d: &[Document]) -> Vec<&str> {
    d.iter().map(|d| d.page_content.as_str()).collect()
}
fn doc(t: &str) -> Vec<Document> {
    vec![document(t.into(), [])]
}

#[test]
fn recursive_chunks_respect_size_and_overlap() {
    let words: Vec<String> = (0..500).map(|i| format!("mot{i}é")).collect();
    let src = words
        .chunks(40)
        .map(|p| p.join(" "))
        .collect::<Vec<_>>()
        .join("\n\n");
    let conf = c(json!({"chunkSize": 100, "chunkOverlap": "20"}));
    let d = split(doc(&src), "recursiveCharacterTextSplitter", &conf).unwrap();
    assert!(d.iter().all(|x| len(&x.page_content) <= 100));
    // Nothing is lost, and neighbours share words.
    for w in &words {
        assert!(d.iter().any(|x| x.page_content.contains(w.as_str())), "{w}");
    }
    let last = d[0].page_content.split_whitespace().last().unwrap();
    assert!(d[1].page_content.contains(last));
    let lines = &d.last().unwrap().metadata["loc"]["lines"];
    assert_eq!(lines["to"], json!(src.lines().count()));
}

fn len(s: &str) -> usize {
    s.chars().count()
}

#[test]
fn splitter_options() {
    let md = "# A\nintro\n## B\ntext b\n```\n# not a title\n```\n## C\ntext c";
    let conf = c(json!({"splitByHeaders": "h2"}));
    let d = split(doc(md), "markdownTextSplitter", &conf).unwrap();
    assert_eq!(d.len(), 3);
    assert!(d[1].page_content.contains("# not a title"));
    let conf = c(json!({"chunkSize": 5, "chunkOverlap": 0, "separator": "|"}));
    let d = split(doc("aa|bb|cccccccc"), "characterTextSplitter", &conf).unwrap();
    assert_eq!(texts(&d), ["aa|bb", "|cccccccc"]);
    let conf = c(json!({"chunkSize": 5, "chunkOverlap": 5}));
    assert!(split(vec![], "recursiveCharacterTextSplitter", &conf).is_err());
    assert_eq!(split(doc("x"), "", &Map::new()).unwrap().len(), 1);
}

#[tokio::test]
async fn text_files() {
    let none = c(json!({}));
    let conf = c(json!({"metadata": "{\"lang\":\"fr\"}", "omitMetadataKeys": "source"}));
    let d = load("textFile", &conf, file("a.txt", *b"\xef\xbb\xbfbonjour"))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["bonjour"]);
    assert_eq!(json!(d[0].metadata), json!({"lang": "fr"}));

    let csv = || file("a.csv", "nom;ville\nAda;Paris\nAlan;Londres");
    let d = load("csvFile", &none, csv()).await.unwrap();
    assert_eq!(
        texts(&d),
        ["nom: Ada\nville: Paris", "nom: Alan\nville: Londres"]
    );
    let one = c(json!({"columnName": "ville"}));
    let d = load("csvFile", &one, csv()).await.unwrap();
    assert_eq!(texts(&d), ["Paris", "Londres"]);

    let json_file = || file("a.json", "{\"a\":{\"title\":\"T\",\"n\":1},\"b\":[\"x\"]}");
    let d = load("jsonFile", &none, json_file()).await.unwrap();
    assert_eq!(texts(&d), ["T", "x"]);
    let title = c(json!({"pointersName": "/title"}));
    let d = load("jsonFile", &title, json_file()).await.unwrap();
    assert_eq!(texts(&d), ["T"]);

    let t = c(json!({"pointerName": "t"}));
    let lines = file("a.jsonl", "{\"t\":\"1\"}\n\n{\"t\":\"2\"}");
    let d = load("jsonlinesFile", &t, lines).await.unwrap();
    assert_eq!(texts(&d), ["1", "2"]);

    let e = load("fileLoader", &none, file("a.exe", "x")).await;
    assert!(e.unwrap_err().to_string().contains("not supported"));
    assert!(
        load("plainText", &c(json!({"text": " "})), vec![])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn docx_paragraphs_and_headings() {
    let xml = r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:r><w:t>Plan &amp; but</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Un </w:t></w:r><w:r><w:t>texte</w:t></w:r></w:p></w:body></w:document>"#;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let options = zip::write::SimpleFileOptions::default();
    z.start_file("word/document.xml", options).unwrap();
    z.write_all(xml.as_bytes()).unwrap();
    let data = z.finish().unwrap().into_inner();
    let none = c(json!({}));
    let d = load("docxFile", &none, file("a.docx", data)).await.unwrap();
    assert_eq!(texts(&d), ["# Plan & but\n\nUn texte"]);
    assert!(load("docxFile", &none, file("a.docx", "x")).await.is_err());
}

fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, xml) in parts {
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(xml.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

const LINKS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Workbook with these sheets: name and rows in XML.
fn workbook(sheets: &[(&str, &str)]) -> Vec<u8> {
    let (mut list, mut links, mut parts) = (String::new(), String::new(), vec![]);
    parts.push(("_rels/.rels".to_string(), format!("<Relationships><Relationship Id=\"r1\" Type=\"{LINKS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")));
    for (i, (name, rows)) in sheets.iter().enumerate() {
        list += &format!(
            "<sheet name=\"{name}\" sheetId=\"{0}\" r:id=\"r{0}\"/>",
            i + 1
        );
        links += &format!(
            "<Relationship Id=\"r{0}\" Type=\"{LINKS}/worksheet\" Target=\"worksheets/s{0}.xml\"/>",
            i + 1
        );
        parts.push((
            format!("xl/worksheets/s{}.xml", i + 1),
            format!("<worksheet><sheetData>{rows}</sheetData></worksheet>"),
        ));
    }
    parts.push((
        "xl/workbook.xml".into(),
        format!("<workbook xmlns:r=\"{LINKS}\"><sheets>{list}</sheets></workbook>"),
    ));
    parts.push((
        "xl/_rels/workbook.xml.rels".into(),
        format!("<Relationships>{links}</Relationships>"),
    ));
    parts.push((
        "xl/sharedStrings.xml".into(),
        "<sst><si><t>Nom</t></si><si><r><t xml:space=\"preserve\">Zoé </t></r><r><t>&amp; Cie</t></r></si></sst>".into(),
    ));
    // Style 1 is a date, style 2 a date with its time, style 3 a duration.
    parts.push(("xl/styles.xml".into(), "<styleSheet><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/><xf numFmtId=\"22\"/><xf numFmtId=\"46\"/></cellXfs></styleSheet>".into()));
    let parts: Vec<(&str, &str)> = parts
        .iter()
        .map(|(n, x)| (n.as_str(), x.as_str()))
        .collect();
    zipped(&parts)
}

#[tokio::test]
async fn workbooks() {
    let sales = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Ventes 2026</t></is></c></row>
        <row r="3"><c r="A3" t="s"><v>0</v></c><c r="B3" t="inlineStr"><is><t>Total</t></is></c><c r="C3" t="inlineStr"><is><t>Date</t></is></c></row>
        <row r="4"><c r="A4" t="s"><v>1</v></c><c r="B4"><v>0.30000000000000004</v></c><c r="C4" s="1"><v>46372</v></c></row>
        <row r="5"><c r="B5"><f>SUM(B4:B4)</f><v>1250</v></c><c r="C5" s="2"><v>46372.75</v></c><c r="D5" t="b"><v>1</v></c></row>
        <row r="6"><c r="A6" t="e"><v>#DIV/0!</v></c><c r="B6"><f>B5*2</f></c><c r="C6" s="3"><v>1.5</v></c></row>"#;
    let alone = r#"<row r="1048576"><c r="XFD1048576" t="inlineStr"><is><t>a|b</t></is></c></row>"#;
    let book = workbook(&[("Ventes", sales), ("Vide", ""), ("Loin", alone)]);
    let none = c(json!({}));
    let d = load("microsoftExcel", &none, file("v.xlsx", book.clone()))
        .await
        .unwrap();
    assert_eq!(
        texts(&d),
        [
            "Ventes 2026",
            "Nom: Zoé & Cie\nTotal: 0.3\nDate: 2026-12-16",
            "Total: 1250\nDate: 2026-12-16 18:00:00\nColumn D: TRUE",
            "Nom: #DIV/0!\nTotal: =B5*2\nDate: 36:00:00",
            "a|b",
        ]
    );
    assert_eq!(
        json!(d[1].metadata),
        json!({"source": "v.xlsx", "worksheet": "Ventes", "line": 4})
    );

    // For a chat, each sheet is a table.
    let d = load(
        "fileLoader",
        &c(json!({"__table": true})),
        file("v.XLSM", book),
    )
    .await
    .unwrap();
    assert_eq!(d.len(), 2);
    assert!(d[0].page_content.starts_with("## Ventes\n\n| Ventes 2026 |  |  |  |\n| --- | --- | --- | --- |\n| Nom | Total | Date |  |\n"), "{}", d[0].page_content);
    assert_eq!(
        d[1].page_content.trim_end(),
        "## Loin\n\n| a\\|b |\n| --- |"
    );

    let error = async |data: Vec<u8>| {
        let e = load("microsoftExcel", &none, file("a.xlsx", data)).await;
        e.unwrap_err().to_string()
    };
    assert!(error(b"x".to_vec()).await.contains("not a XLSX"));
    assert!(
        error(zipped(&[("a.xml", "<a/>")]))
            .await
            .contains("not a XLSX")
    );
    assert!(
        error(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec())
            .await
            .contains("password")
    );
    assert!(error(workbook(&[("Vide", "")])).await.contains("no text"));
    // 200 MB in a file of 200 KB.
    let huge = " ".repeat(200 << 20);
    let e = error(workbook(&[("a", &huge)])).await;
    assert!(e.contains("too large once decompressed"), "{e}");
}

#[tokio::test]
async fn presentations() {
    let shape = |kind: &str, paragraphs: &[&str]| {
        let ph = if kind.is_empty() {
            String::new()
        } else {
            format!("<p:nvSpPr><p:nvPr><p:ph type=\"{kind}\"/></p:nvPr></p:nvSpPr>")
        };
        let p: String = paragraphs
            .iter()
            .map(|t| format!("<a:p><a:r><a:t>{t}</a:t></a:r></a:p>"))
            .collect();
        format!("<p:sp>{ph}<p:txBody>{p}</p:txBody></p:sp>")
    };
    let slide = |x: String| {
        format!(
            "<p:sld xmlns:p=\"p\" xmlns:a=\"a\" xmlns:mc=\"mc\"><p:cSld><p:spTree>{x}</p:spTree></p:cSld></p:sld>"
        )
    };
    let cell =
        |t: &str| format!("<a:tc><a:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></a:txBody></a:tc>");
    let first = slide(
        shape("ctrTitle", &["Bilan &amp; suite"])
            + &shape("", &["Un", "Deux"])
            + &shape("sldNum", &["1"]),
    );
    let second = slide(format!(
        "{}<p:graphicFrame><a:tbl><a:tr>{}{}</a:tr><a:tr>{}{}</a:tr></a:tbl></p:graphicFrame><mc:AlternateContent><mc:Choice>{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>",
        shape("title", &["Budget"]),
        cell("Poste"),
        cell("Euros"),
        cell("Voyage"),
        cell("900"),
        shape("", &["Fin"]),
        shape("", &["Fin"])
    ));
    let notes = slide(shape("body", &["Parler lentement"]) + &shape("sldNum", &["2"]));
    let list = format!(
        "<p:presentation xmlns:p=\"p\" xmlns:r=\"{LINKS}\"><p:sldIdLst><p:sldId id=\"256\" r:id=\"r7\"/><p:sldId id=\"257\" r:id=\"r3\"/></p:sldIdLst></p:presentation>"
    );
    // The order is that of the presentation, not that of the names of the files.
    let links = "<Relationships><Relationship Id=\"r7\" Type=\"x/slide\" Target=\"slides/slide2.xml\"/><Relationship Id=\"r3\" Type=\"x/slide\" Target=\"/ppt/slides/slide1.xml\"/></Relationships>";
    let deck = zipped(&[
        ("ppt/presentation.xml", &list),
        ("ppt/_rels/presentation.xml.rels", links),
        ("ppt/slides/slide2.xml", &first),
        ("ppt/slides/slide1.xml", &second),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            "<Relationships><Relationship Id=\"r1\" Type=\"x/notesSlide\" Target=\"../notesSlides/n1.xml\"/></Relationships>",
        ),
        ("ppt/notesSlides/n1.xml", &notes),
    ]);
    let none = c(json!({}));
    let d = load("microsoftPowerpoint", &none, file("d.pptx", deck.clone()))
        .await
        .unwrap();
    assert_eq!(
        texts(&d),
        [
            "# Bilan & suite\n\nUn\nDeux",
            "# Budget\n\nPoste | Euros\nVoyage | 900\n\nFin\n\nNotes: Parler lentement",
        ]
    );
    assert_eq!(
        json!(d[1].metadata),
        json!({"source": "d.pptx", "loc": {"pageNumber": 2}, "pptx": {"totalSlides": 2}})
    );

    // The slides are the pages of the segments, and their titles the sections.
    let s = sources("microsoftPowerpoint", "l", &none, file("d.pptx", deck), 1)
        .await
        .unwrap();
    assert_eq!(spans(&s), [(1, 1), (2, 2)]);
    assert_eq!(s[0].segments[1].section_path, "Budget");
    assert_eq!(
        json!(s[0].segments[1].metadata),
        json!({"source": "d.pptx", "pptx": {"totalSlides": 2}})
    );

    let e = load(
        "microsoftPowerpoint",
        &none,
        file("a.pptx", workbook(&[("a", "")])),
    )
    .await;
    assert!(e.unwrap_err().to_string().contains("not a PPTX"));
}

/// Page of a test PDF: a line of text, or a picture (dictionary, data, rotation).
enum Page<'a> {
    Text(&'a str),
    Picture(String, Vec<u8>, i64),
    /// Drawing instructions, without text.
    Drawing(&'a str),
}

fn pdf_of(pages: &[Page]) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        vec![],
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    let mut kids = vec![];
    for page in pages {
        let id = objects.len() + 1;
        kids.push(format!("{id} 0 R"));
        let stream = |dict: &str, data: &[u8]| {
            let mut o = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
            o.extend_from_slice(data);
            o.extend_from_slice(b"\nendstream");
            o
        };
        match page {
            Page::Text(t) => {
                objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", id + 1).into_bytes());
                objects.push(stream(
                    "",
                    format!("BT /F1 12 Tf 20 200 Td ({t}) Tj ET").as_bytes(),
                ));
            }
            Page::Drawing(d) => {
                objects.push(
                    format!(
                        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents {} 0 R >>",
                        id + 1
                    )
                    .into_bytes(),
                );
                objects.push(stream("", d.as_bytes()));
            }
            Page::Picture(dict, data, turn) => {
                objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Rotate {turn} /Resources << /XObject << /Im1 {} 0 R >> >> /Contents {} 0 R >>", id + 2, id + 1).into_bytes());
                objects.push(stream("", b"q 300 0 0 300 0 0 cm /Im1 Do Q"));
                objects.push(stream(
                    &format!("/Type /XObject /Subtype /Image {dict}"),
                    data,
                ));
            }
        }
    }
    objects[1] = format!(
        "<< /Type /Pages /Count {} /Kids [{}] >>",
        pages.len(),
        kids.join(" ")
    )
    .into_bytes();
    let (mut out, mut table) = (b"%PDF-1.4\n".to_vec(), String::new());
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let (start, n) = (out.len(), objects.len() + 1);
    out.extend_from_slice(format!("xref\n0 {n}\n0000000000 65535 f \n{table}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF").as_bytes());
    out
}

/// Grey of a pixel of a picture given to a model.
fn grey(b64: &Value, x: u32, y: u32) -> (u32, u32, u8) {
    use base64::Engine;
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(b64.as_str().unwrap())
        .unwrap();
    let img = image::load_from_memory(&jpeg).unwrap().to_luma8();
    (img.width(), img.height(), img.get_pixel(x, y).0[0])
}

#[tokio::test]
async fn scanned_pages() {
    // A photograph: dark square in the top left corner.
    let mut photo = image::RgbImage::from_pixel(300, 400, image::Rgb([250, 250, 250]));
    for x in 0..100 {
        for y in 0..100 {
            photo.put_pixel(x, y, image::Rgb([10, 10, 10]));
        }
    }
    let mut jpeg = vec![];
    photo
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut jpeg, 90,
        ))
        .unwrap();
    // One bit per sample, read the other way round: the left half is black. The page is turned.
    let row: Vec<u8> = [vec![0xff; 25], vec![0; 25]].concat();
    let bits = row.repeat(300);
    // A fax: black rectangle in the top left corner.
    let mut fax = fax::encoder::Encoder::new(fax::VecWriter::new());
    for y in 0..220 {
        let line = (0..256).map(|x| {
            if x < 128 && y < 110 {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        fax.encode_line(line, 256).unwrap();
    }
    let fax = fax.finish().unwrap().finish();
    let pages = [
        Page::Text("Introduction"),
        Page::Picture("/Width 300 /Height 400 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode".into(), jpeg, 0),
        Page::Picture("/Width 400 /Height 300 /ColorSpace /DeviceGray /BitsPerComponent 1 /Decode [1 0]".into(), bits, 90),
        Page::Picture("/Width 256 /Height 220 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 256 /Rows 220 >>".into(), fax, 0),
    ];
    let scan = pdf_of(&pages);
    let wanted = c(json!({"__images": 10}));
    let d = load("pdfFile", &wanted, file("scan.pdf", scan.clone()))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["Introduction", "", "", ""]);
    assert!(d[0].metadata.get(IMAGES).is_none());
    let pic = |i: usize| d[i].metadata[IMAGES][0].clone();
    assert_eq!(d[1].metadata[IMAGES].as_array().unwrap().len(), 1);
    // Pages of 300 points drawn at 150 dpi; the picture fills the page.
    let (w, h, dark) = grey(&pic(1), 50, 50);
    assert_eq!((w, h), (625, 625));
    assert!(dark < 60 && grey(&pic(1), 550, 550).2 > 200, "{dark}");
    let (w, h, dark) = grey(&pic(2), 312, 150);
    assert_eq!((w, h), (625, 625));
    assert!(
        dark < 60 && grey(&pic(2), 312, 470).2 > 200,
        "turned by a quarter: {dark}"
    );
    let (_, _, dark) = grey(&pic(3), 150, 150);
    assert!(dark < 60 && grey(&pic(3), 470, 470).2 > 200, "{dark}");

    // The pictures are the pages of the segments, and part of the content.
    let s = sources(
        "pdfFile",
        "l",
        &c(json!({})),
        file("scan.pdf", scan.clone()),
        2,
    )
    .await
    .unwrap();
    let segs = &s[0].segments;
    assert_eq!(spans(&s), [(1, 2), (3, 4)]);
    assert_eq!((segs[0].images.len(), segs[1].images.len()), (1, 2));
    assert_eq!(
        (segs[0].text.as_str(), segs[1].text.as_str()),
        ("Introduction", "")
    );
    assert!(segs.iter().all(|x| x.metadata.get(IMAGES).is_none()));
    let other = pdf_of(&[
        Page::Text("Introduction"),
        Page::Picture(
            "/Width 300 /Height 300 /ColorSpace /DeviceGray /BitsPerComponent 8".into(),
            vec![0; 90000],
            0,
        ),
    ]);
    let o = sources("pdfFile", "l", &c(json!({})), file("scan.pdf", other), 2)
        .await
        .unwrap();
    assert_ne!(o[0].content_hash, s[0].content_hash);

    // Without a model that reads them, or beyond the limit, or in a format that is not read.
    let only = pdf_of(&pages[3..]);
    let e = load("pdfFile", &c(json!({})), file("a.pdf", only.clone()))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("a model that reads images"), "{e}");
    let one = c(json!({"__images": 1}));
    let e = load("pdfFile", &one, file("a.pdf", scan))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("3 pages have no text"), "{e}");
    let blank = pdf_of(&[
        Page::Drawing(""),
        Page::Drawing("1 1 1 rg 0 0 300 300 re f"),
    ]);
    let e = load("pdfFile", &wanted, file("a.pdf", blank))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("neither text nor pictures"), "{e}");

    // A drawing without text is a picture too: the page is drawn, not its images taken.
    let drawing = pdf_of(&[Page::Drawing("0 0 1 rg 0 150 150 150 re f")]);
    let d = load("pdfFile", &wanted, file("a.pdf", drawing))
        .await
        .unwrap();
    let rgb = {
        use base64::Engine;
        let b = d[0].metadata[IMAGES][0].as_str().unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD.decode(b).unwrap();
        image::load_from_memory(&jpeg).unwrap().to_rgb8()
    };
    let (blue, white) = (rgb.get_pixel(100, 100).0, rgb.get_pixel(500, 500).0);
    assert!(
        blue[2] > 200 && blue[0] < 60 && white.iter().all(|c| *c > 240),
        "{blue:?} {white:?}"
    );
}

#[tokio::test]
async fn every_page_as_a_picture() {
    let pdf = pdf_of(&[
        Page::Text("Introduction"),
        Page::Drawing("0 0 0 rg 20 20 260 120 re f"),
    ]);
    let all = c(json!({"__images": 5, "__allPages": true}));
    let d = load("pdfFile", &all, file("a.pdf", pdf.clone()))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["Introduction", ""]);
    // The line of text is drawn in the top left part of the page, with a standard font.
    let (w, h, _) = grey(&d[0].metadata[IMAGES][0], 0, 0);
    assert_eq!((w, h), (625, 625));
    let ink = {
        use base64::Engine;
        let b = d[0].metadata[IMAGES][0].as_str().unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD.decode(b).unwrap();
        let img = image::load_from_memory(&jpeg).unwrap().to_luma8();
        let dark = |x0: u32, x1: u32, y0: u32, y1: u32| {
            (x0..x1)
                .flat_map(|x| (y0..y1).map(move |y| (x, y)))
                .filter(|&(x, y)| img.get_pixel(x, y).0[0] < 128)
                .count()
        };
        (dark(30, 300, 170, 230), dark(0, 625, 300, 625))
    };
    assert!(ink.0 > 300 && ink.1 == 0, "{ink:?}");
    assert!(grey(&d[1].metadata[IMAGES][0], 300, 500).2 < 60);
    // Within the limit only.
    let e = load(
        "pdfFile",
        &c(json!({"__images": 1, "__allPages": true})),
        file("a.pdf", pdf),
    )
    .await
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("2 pages; at most 1 pages can be given as pictures"),
        "{e}"
    );
}

/// PDF document with one line of text on each page.
fn pdf(lines: &[&str]) -> Vec<u8> {
    book(lines, &[])
}

/// The same with bookmarks: page (from 1) and title.
fn book(lines: &[&str], chapters: &[(usize, &str)]) -> Vec<u8> {
    let kids: Vec<String> = (0..lines.len())
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            lines.len(),
            kids.join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    for (i, l) in lines.iter().enumerate() {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
        let s = format!("BT /F1 12 Tf 20 200 Td ({l}) Tj ET");
        objects.push(format!("<< /Length {} >>\nstream\n{s}\nendstream", s.len()));
    }
    if !chapters.is_empty() {
        let root = objects.len() + 1;
        let last = root + chapters.len();
        objects[0] = format!("<< /Type /Catalog /Pages 2 0 R /Outlines {root} 0 R >>");
        objects.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {last} 0 R /Count {} >>",
            root + 1,
            chapters.len()
        ));
        for (i, (page, title)) in chapters.iter().enumerate() {
            let next = if i + 1 < chapters.len() {
                format!("/Next {} 0 R", root + i + 2)
            } else {
                String::new()
            };
            objects.push(format!(
                "<< /Title ({title}) /Parent {root} 0 R {next} /Dest [{} 0 R /Fit] >>",
                4 + (page - 1) * 2
            ));
        }
    }
    let mut out = "%PDF-1.4\n".to_string();
    let mut table = String::new();
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let (start, n) = (out.len(), objects.len() + 1);
    out += &format!(
        "xref\n0 {n}\n0000000000 65535 f \n{table}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    );
    out.into_bytes()
}

#[tokio::test]
async fn pdf_pages() {
    let data = pdf(&["First page", "Second page"]);
    let none = c(json!({}));
    let d = load("pdfFile", &none, file("a.pdf", data.clone()))
        .await
        .unwrap();
    assert_eq!(d.len(), 2);
    assert!(d[1].page_content.contains("Second page"), "{d:?}");
    assert_eq!(d[1].metadata["loc"]["pageNumber"], 2);
    let whole = c(json!({"usage": "perFile"}));
    let d = load("fileLoader", &whole, file("a.pdf", data))
        .await
        .unwrap();
    assert_eq!(d.len(), 1);
    assert!(
        load("pdfFile", &none, file("a.pdf", "nothing"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn folder_of_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for (n, t) in [("a.md", "one"), ("b.bin", "\0"), ("sub/c.txt", "two")] {
        std::fs::write(dir.path().join(n), t).unwrap();
    }
    let path = dir.path().display().to_string();
    let conf = |r: bool| c(json!({"folderPath": path, "recursive": r}));
    let d = load("folderFiles", &conf(false), vec![]).await.unwrap();
    assert_eq!(texts(&d), ["one"]);
    let d = load("folderFiles", &conf(true), vec![]).await.unwrap();
    assert_eq!(texts(&d), ["one", "two"]);
}

#[test]
fn code_splitter() {
    let conf = |l: &str| c(json!({"language": l, "chunkSize": 35, "chunkOverlap": 0}));
    let rust = "use std::fmt;\n\nfn one() -> u8 {\n    1\n}\n\nfn two() -> u8 {\n    2\n}\n";
    let d = split(doc(rust), "codeTextSplitter", &conf("rust")).unwrap();
    assert_eq!(
        texts(&d),
        [
            "use std::fmt;",
            "fn one() -> u8 {\n    1\n}",
            "fn two() -> u8 {\n    2\n}"
        ]
    );
    assert_eq!(d[2].metadata["loc"]["lines"], json!({"from": 7, "to": 9}));
    let python = "import os\n\nclass A:\n    def f(self):\n        return 1\n    def g(self):\n        return 2\n";
    let d = split(doc(python), "codeTextSplitter", &conf("python")).unwrap();
    assert_eq!(d.len(), 4, "{:?}", texts(&d));
    assert!(texts(&d)[3].starts_with("def g"));
    for l in ["", "klingon"] {
        assert!(split(vec![], "codeTextSplitter", &conf(l)).is_err());
    }
}

#[test]
fn token_splitter() {
    let conf = |e: &str, size: usize, overlap: usize| {
        c(json!({"encodingName": e, "chunkSize": size, "chunkOverlap": overlap}))
    };
    // One token for each of these words, in all the encodings.
    let text = "one two three four five six seven";
    let run = |c| split(doc(text), "tokenTextSplitter", &c).unwrap();
    assert_eq!(
        texts(&run(conf("cl100k_base", 3, 1))),
        ["one two three", "three four five", "five six seven"]
    );
    assert_eq!(
        texts(&run(conf("", 4, 0))),
        ["one two three four", "five six seven"]
    );
    for e in ["gpt2", "r50k_base", "p50k_base", "p50k_edit", "o200k_base"] {
        assert_eq!(run(conf(e, 100, 0)).len(), 1, "{e}");
    }
    // The characters made of several tokens stay whole.
    let emoji = "🦀🧪🦀🧪é漢字";
    let d = split(doc(emoji), "tokenTextSplitter", &conf("gpt2", 1, 0)).unwrap();
    assert_eq!(texts(&d).concat(), emoji);
    assert!(split(doc("a"), "tokenTextSplitter", &conf("x", 4, 0)).is_err());
}

/// Only with a browser on the computer, one to three minutes: `cargo test -p vibeflow-rag -- --ignored browser`
#[tokio::test]
#[ignore = "starts the browser of this computer"]
async fn pages_opened_in_a_browser() {
    use axum::response::Html;
    use axum::{Router, routing::get};
    let home = "<title>Shop</title><div id=root>loading</div><script>alert('hi');setTimeout(() => { root.innerHTML = '<h1>Made by a script</h1><p class=k>Price</p><a href=/two>next</a>'; root.className = 'ready' }, 700)</script>";
    let app = Router::new()
        .route("/", get(move || async move { Html(home) }))
        .route(
            "/two",
            get(|| async { Html("<div class=ready>Second</div>") }),
        )
        .route(
            "/gone",
            get(|| async { (axum::http::StatusCode::NOT_FOUND, Html("<p>Gone</p>")) }),
        )
        .route(
            "/file",
            get(|| async { ([("content-type", "application/zip")], "PK") }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let run = |n: &'static str, v: Value| async move { load(n, &c(v), vec![]).await };
    let (a, b) = ("playwrightWebScraper", "puppeteerWebScraper");
    // Too early: the script has not written anything.
    let d = run(a, json!({"url": url})).await.unwrap();
    assert_eq!(texts(&d), ["loading"]);
    let wait = json!({"url": url, "waitForSelector": ".ready", "relativeLinksMethod": "webCrawl"});
    let d = run(b, wait).await.unwrap();
    assert_eq!(texts(&d), ["# Made by a script\n\nPrice\n\nnext", "Second"]);
    assert_eq!(d[0].metadata["title"], "Shop");
    let idle = json!({"url": url, "waitUntilGoToOption": "networkidle0", "waitForSelector": ".k", "cssSelector": ".k"});
    assert_eq!(texts(&run(b, idle).await.unwrap()), ["Price"]);
    for (path, why) in [
        ("none", "answered with an error"),
        ("gone", "answered 404"),
        ("file", "not a web page"),
    ] {
        let e = run(a, json!({"url": format!("{url}{path}")}))
            .await
            .unwrap_err();
        assert!(e.to_string().contains(why), "{e}");
    }
    let e = run(a, json!({"url": "http://127.0.0.1:1/"}))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("cannot be reached"), "{e}");
    let e = run(a, json!({"url": url, "waitUntilGoToOption": "x"}))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("Wait Until"), "{e}");
    // The browsers are closed after the answer.
    let all = browser::AT_ONCE as u32;
    let _closed = browser::ROOM.acquire_many(all).await.unwrap();
}

#[tokio::test]
async fn web_pages() {
    use axum::response::Html;
    use axum::{Router, routing::get};
    let home = "<html><head><title>Home</title><style>p{}</style></head><body><script>x()</script><h1>Hello <b>you</b></h1><ul><li>a</li><li>b</li></ul><p><a href='/two#x'>next</a> <a href='https://example.com/'>out</a></p></body></html>";
    let app = Router::new()
        .route("/", get(move || async move { Html(home) }))
        .route(
            "/two",
            get(|| async { Html("<p class='k'>Second</p><p>rest</p>") }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let run = |v: Value| async move { load("cheerioWebScraper", &c(v), vec![]).await };
    let d = run(json!({"url": url})).await.unwrap();
    assert_eq!(texts(&d), ["# Hello you\n\n- a\n- b\n\nnext out"]);
    assert_eq!(d[0].metadata["title"], "Home");
    // The links to the other sites are not followed.
    let d = run(json!({"url": url, "relativeLinksMethod": "webCrawl", "limit": "5"}))
        .await
        .unwrap();
    assert_eq!(d.len(), 2);
    let d = run(json!({"url": format!("{url}two"), "selector": ".k"}))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["Second"]);
    let e = run(json!({"url": format!("{url}none")})).await.unwrap_err();
    assert!(e.to_string().contains("404"), "{e}");
}

/// `(start, end)` of the segments of the only source.
fn spans(s: &[Source]) -> Vec<(usize, usize)> {
    assert_eq!(s.len(), 1);
    let s = &s[0].segments;
    assert!(s.iter().enumerate().all(|(i, x)| x.index == i + 1));
    s.iter().map(|x| (x.page_start, x.page_end)).collect()
}

#[tokio::test]
async fn segments_of_a_pdf() {
    let lines: Vec<String> = (1..=10).map(|i| format!("Text of page {i}")).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let conf = c(json!({"usage": "perFile", "metadata": "{\"lang\": \"fr\"}"}));
    let run = async || {
        sources("pdfFile", "l1", &conf, file("a.pdf", pdf(&lines)), 3)
            .await
            .unwrap()
    };
    let s = run().await;
    assert_eq!(spans(&s), [(1, 3), (4, 6), (7, 9), (10, 10)]);
    let x = &s[0].segments[3];
    assert_eq!(x.file_name(), "segment-0004-pages-10-10.md");
    assert_eq!(x.metadata["lang"], "fr");
    assert_eq!(x.metadata["source"], "a.pdf");
    let path = segment_path(&s[0].id, 1, x);
    assert_eq!(
        path,
        format!(
            "{}/v1/segment-0004-pages-10-10.md",
            source_id("l1", "a.pdf")
        )
    );
    // Played again: the same identity; another loader is another source.
    let again = run().await;
    assert_eq!(
        (&again[0].id, &again[0].content_hash),
        (&s[0].id, &s[0].content_hash)
    );
    assert_eq!(again[0].segments, s[0].segments);
    assert_ne!(source_id("l2", "a.pdf"), s[0].id);
}

#[tokio::test]
async fn segments_follow_the_chapters() {
    let data = book(
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        &[(1, "One"), (3, "Two"), (8, "Three")],
    );
    let s = sources("pdfFile", "l", &Map::new(), file("a.pdf", data), 3)
        .await
        .unwrap();
    assert_eq!(spans(&s), [(1, 2), (3, 5), (6, 7), (8, 8)]);
    let names: Vec<&str> = s[0]
        .segments
        .iter()
        .map(|s| s.section_path.as_str())
        .collect();
    assert_eq!(names, ["One", "Two", "Two", "Three"]);
    assert!(!s[0].segments[0].metadata.contains_key(OUTLINE));
}

#[tokio::test]
async fn segments_of_texts_and_rows() {
    let part = |t: &str, n: usize| format!("# {t}\n\n{}\n\n", "mot ".repeat(n));
    // 2 000, 2 000 and 14 000 characters; pages of 3 000.
    let t = part("A", 500) + &part("B", 500) + &part("C", 3500);
    let conf = c(json!({"text": t}));
    let s = sources("plainText", "l", &conf, vec![], 2).await.unwrap();
    let names: Vec<&str> = s[0]
        .segments
        .iter()
        .map(|s| s.section_path.as_str())
        .collect();
    assert_eq!(names, ["A", "C", "C", "C"]);
    assert!(s[0].segments.iter().all(|s| len(&s.text) <= 6000));
    let words: usize = s[0]
        .segments
        .iter()
        .map(|s| s.text.matches("mot").count())
        .sum();
    assert_eq!(words, 4500);

    let rows: String = (0..1000).map(|i| format!("{i}\n")).collect();
    let data = format!("id\n{rows}");
    let s = sources("csvFile", "l", &Map::new(), file("a.csv", data), 3)
        .await
        .unwrap();
    // 200 rows a page: 5 pages.
    assert_eq!(spans(&s), [(1, 3), (4, 5)]);
    assert_eq!(s[0].segments[1].text.matches("id: ").count(), 400);
}

#[test]
fn cleaning() {
    let src = "#Tag\n##Titre\nL\u{2019}e\u{301}tat de\u{a0}\u{a0}\u{a0}l\u{2019}of\u{fb01}ce est un exem-\nple clair.\n\u{2022} un\n* deux\n|a|b|\n|---|---|\n\n\n\nfin\u{7}\n```\n* code\n```";
    let want = "#Tag\n## Titre\nL\u{2019}\u{e9}tat de l\u{2019}office est un exemple\nclair.\n- un\n- deux\n| a | b |\n| --- | --- |\n\nfin\n```\n* code\n```";
    assert_eq!(clean(src), want);
    assert_eq!(clean(want), want);
    assert_eq!(clean("Jean-\nPierre"), "Jean-\nPierre");
}

#[test]
fn heads_and_feet_are_removed() {
    let page = |i: usize| {
        format!(
            "ACME - rapport\n\nContenu {0}\nligne\nautre\nencore\nplus {0}\n\nPage {i} sur 4",
            "x".repeat(i)
        )
    };
    let out = clean::pages((1..=4).map(page).collect());
    assert_eq!(out[1], "Contenu xx\nligne\nautre\nencore\nplus xx");
    // Numbers that do not follow the pages belong to the text.
    let titles = ["Chapitre 4", "Chapitre 9", "Chapitre 2"].map(|t| format!("{t}\n\nTexte {t}"));
    assert_eq!(clean::pages(titles.to_vec()), titles);
    // Too few pages to tell a repetition; a number alone is still removed.
    assert_eq!(clean::pages(vec!["A\nb\n12".into()]), ["A\nb"]);
}

#[test]
fn keyword_search() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("bm25");
    assert!(
        keyword::search(&d, "x", 5)
            .unwrap_err()
            .to_string()
            .contains("missing")
    );
    let add = |l: &[(&str, &str)]| -> Vec<(String, String)> {
        l.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    let first = add(&[
        ("1", "Le chat dort"),
        ("2", "Une \u{c9}t\u{e9} \u{e0} la mer"),
        ("3", "Le chien et le chat, le chat"),
    ]);
    keyword::write(&d, &[], &first).unwrap();
    let ids = |q: &str| -> Vec<String> {
        keyword::search(&d, q, 5)
            .unwrap()
            .into_iter()
            .map(|x| x.0)
            .collect()
    };
    assert_eq!(ids("ete"), ["2"]);
    assert_eq!(ids("CHAT: AND (").len(), 2);
    assert!(ids("()").is_empty());
    keyword::write(&d, &["2".into()], &add(&[("1", "Un oiseau")])).unwrap();
    assert!(ids("ete").is_empty());
    assert_eq!(
        (ids("oiseau"), ids("chat")),
        (vec!["1".to_string()], vec!["3".to_string()])
    );
}

#[test]
fn reciprocal_rank_fusion() {
    let l = |s: &str| -> Vec<String> { s.split(' ').map(String::from).collect() };
    let lists = [l("a b c"), l("b a"), l("d b")];
    let r = rrf(lists.iter().map(Vec::as_slice), RRF_K);
    let score = |i: &str| r.iter().find(|x| x.0 == i).unwrap().1;
    let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-6, "{a} {b}");
    near(score("b"), 1.0 / 62.0 + 1.0 / 61.0 + 1.0 / 62.0);
    near(score("a"), 1.0 / 61.0 + 1.0 / 62.0);
    near(score("d"), 1.0 / 61.0);
    near(score("c"), 1.0 / 63.0);
    let order: Vec<&str> = r.iter().map(|x| x.0.as_str()).collect();
    assert_eq!(order, ["b", "a", "d", "c"]);
    let mut n = r.clone();
    normalize(&mut n);
    assert_eq!(n[0].1, 1.0);
}

#[test]
fn context_within_the_budget() {
    let p = |d: &str, t: &str| Passage {
        document: d.into(),
        title: format!("{d}.md"),
        text: t.into(),
    };
    let long = "x".repeat(400);
    let list = [
        p("a", "premier"),
        p("b", "deuxi\u{e8}me"),
        p("a", "troisi\u{e8}me"),
        p("c", &long),
    ];
    let x = context(&list, &["Ada \u{2014}works_for\u{2192} ACME".into()], 60);
    assert_eq!(x.used, [0, 2, 1]);
    assert!(
        x.text.starts_with("[1] a.md\npremier\n\n[2] a.md\ntroisi"),
        "{}",
        x.text
    );
    assert!(
        x.text
            .ends_with("Known relations:\n- Ada \u{2014}works_for\u{2192} ACME"),
        "{}",
        x.text
    );
    assert!(x.tokens <= 60);
}

fn epub(chapters: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let mut put = |name: &str, text: &str| {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(text.as_bytes()).unwrap();
    };
    put(
        "META-INF/container.xml",
        r#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#,
    );
    let (mut items, mut order) = (String::new(), String::new());
    for (i, (name, text)) in chapters.iter().enumerate() {
        items.insert_str(
            0,
            &format!(r#"<item id="c{i}" href="{name}" media-type="application/xhtml+xml"/>"#),
        );
        order.push_str(&format!(r#"<itemref idref="c{i}"/>"#));
        put(
            &format!("OEBPS/{}", name.replace("%20", " ")),
            &format!("<html><head><title>x</title></head><body>{text}</body></html>"),
        );
    }
    put(
        "OEBPS/book.opf",
        &format!(
            "<package xmlns:dc=\"d\"><metadata><dc:title>Contes &amp; l\u{e9}gendes</dc:title></metadata><manifest>{items}<item id=\"css\" href=\"a.css\" media-type=\"text/css\"/></manifest><spine>{order}</spine></package>"
        ),
    );
    z.finish().unwrap().into_inner()
}

#[tokio::test]
async fn epub_chapters_follow_the_order_of_reading() {
    let book = epub(&[
        ("text/un%20deux.xhtml", "<h1>Le loup</h1><p>Il court.</p>"),
        ("text/b.xhtml", "<p>Sans titre</p>"),
        ("text/vide.xhtml", ""),
    ]);
    let d = load("epubFile", &Map::new(), file("a.epub", book.clone()))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["# Le loup\n\nIl court.", "Sans titre"]);
    let want = json!({"source": "a.epub", "title": "Contes & l\u{e9}gendes", "chapter": 1, "chapterTitle": "Le loup"});
    assert_eq!(json!(d[0].metadata), want);
    assert_eq!(d[1].metadata["chapterTitle"], "x");
    let whole = c(json!({"usage": "perFile"}));
    let d = load("epubFile", &whole, file("a.epub", book.clone()))
        .await
        .unwrap();
    assert_eq!(texts(&d), ["# Le loup\n\nIl court.\n\nSans titre"]);
    // A hybrid store reads one source, with its headings.
    let s = sources(
        "epubFile",
        "l",
        &Map::new(),
        file("a.epub", book.clone()),
        3,
    )
    .await
    .unwrap();
    assert_eq!((s.len(), s[0].segments.len()), (1, 1));
    assert_eq!(
        load("fileLoader", &Map::new(), file("a.epub", book))
            .await
            .unwrap()
            .len(),
        2
    );
    let e = load(
        "epubFile",
        &Map::new(),
        file("a.epub", workbook(&[("a", "")])),
    )
    .await;
    assert!(e.unwrap_err().to_string().contains("not an EPUB"));
}

#[tokio::test]
async fn notion_export_and_function() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("Projet");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(
        sub.join("Plan b34ca03f219c4420a6046fc4bdfdf7b4.md"),
        "# Plan",
    )
    .unwrap();
    std::fs::write(sub.join("base.csv"), "a,b").unwrap();
    let conf = c(json!({"notionFolder": dir.path().display().to_string()}));
    let d = load("notionFolder", &conf, vec![]).await.unwrap();
    assert_eq!(
        (texts(&d), &d[0].metadata["title"]),
        (vec!["# Plan"], &json!("Plan"))
    );

    let run = |v: Value| async move { load(FUNCTION, &Map::new(), file("f", v.to_string())).await };
    let d = run(json!([{"pageContent": "a", "metadata": {"n": 1}}, {"pageContent": "b"}])).await;
    let d = d.unwrap();
    assert_eq!(
        (texts(&d), &d[0].metadata["n"]),
        (vec!["a", "b"], &json!(1))
    );
    assert_eq!(texts(&run(json!("seul")).await.unwrap()), ["seul"]);
    for bad in [
        json!(3),
        json!([{"text": "a"}]),
        json!([{"pageContent": "a", "metadata": 1}]),
    ] {
        assert!(
            run(bad)
                .await
                .unwrap_err()
                .to_string()
                .contains("pageContent")
        );
    }
}

#[test]
fn links_are_written_with_their_address() {
    let url = reqwest::Url::parse("https://a.example/zoo/home").unwrap();
    let html = "<ul><li><a href='prices?d=1#top'>\n <b>Our</b> prices</a>, <a href='/x'><img></a><a href='mailto:a@b.c'>mail</a></ul><a>none</a>";
    let p = html::page_with_links(html, &url).unwrap();
    assert_eq!(
        p.text,
        "- [Our prices](https://a.example/zoo/prices?d=1#top), mail\n\nnone"
    );
    let p = html::page(html, "", &url).unwrap();
    assert_eq!(p.text, "- Our prices, mail\n\nnone");
}
