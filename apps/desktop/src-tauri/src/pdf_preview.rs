use research_core::{Error, Result, Workspace};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub(crate) struct PdfPreview {
    page_count: u32,
    data_url: String,
}

#[cfg(not(windows))]
pub(crate) fn render(_: &Workspace, _: Uuid, _: u32) -> Result<PdfPreview> {
    Err(Error::new(
        "UNSUPPORTED_PLATFORM",
        "内置 PDF 预览仅在 Windows 上开放",
    ))
}

#[cfg(windows)]
pub(crate) fn render(workspace: &Workspace, id: Uuid, page: u32) -> Result<PdfPreview> {
    use base64::{Engine, engine::general_purpose::STANDARD};

    if page == 0 {
        return Err(Error::new("INVALID_INPUT", "PDF 页码从 1 开始"));
    }
    let bytes = workspace.verified_pdf_attachment(id)?;
    let (page_count, png) = windows_pdf::render(&bytes, page)?;
    Ok(PdfPreview {
        page_count,
        data_url: format!("data:image/png;base64,{}", STANDARD.encode(png)),
    })
}

#[cfg(windows)]
mod windows_pdf {
    use research_core::{Error, Result};
    use windows::{
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Graphics::Imaging::BitmapEncoder,
        Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    };

    struct Apartment;

    impl Apartment {
        fn enter() -> Result<Self> {
            // The command runs on a blocking worker, and Windows Runtime is initialized per thread.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(windows_error)?;
            Ok(Self)
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            // All Windows Runtime objects created on this thread have been dropped.
            unsafe { RoUninitialize() };
        }
    }

    fn windows_error(error: windows::core::Error) -> Error {
        Error::new(
            "PDF_PREVIEW_FAILED",
            "无法预览该 PDF，请检查文件或使用系统程序打开",
        )
        .with_details(serde_json::json!({"windows_error": error.to_string()}))
    }

    pub(super) fn render(bytes: &[u8], page: u32) -> Result<(u32, Vec<u8>)> {
        let _apartment = Apartment::enter()?;
        let source = InMemoryRandomAccessStream::new().map_err(windows_error)?;
        let writer =
            DataWriter::CreateDataWriter(&source.GetOutputStreamAt(0).map_err(windows_error)?)
                .map_err(windows_error)?;
        writer.WriteBytes(bytes).map_err(windows_error)?;
        if writer
            .StoreAsync()
            .and_then(|op| op.join())
            .map_err(windows_error)? as usize
            != bytes.len()
        {
            return Err(Error::new("PDF_PREVIEW_FAILED", "未能完整读取 PDF"));
        }
        writer.DetachStream().map_err(windows_error)?;
        let document = PdfDocument::LoadFromStreamAsync(&source)
            .and_then(|op| op.join())
            .map_err(windows_error)?;
        let count = document.PageCount().map_err(windows_error)?;
        if page > count {
            return Err(Error::new("INVALID_INPUT", "PDF 页码超出范围"));
        }
        let page = document.GetPage(page - 1).map_err(windows_error)?;
        let size = page.Size().map_err(windows_error)?;
        if !size.Width.is_finite()
            || !size.Height.is_finite()
            || size.Width <= 0.0
            || size.Height <= 0.0
        {
            return Err(Error::new("PDF_PREVIEW_FAILED", "PDF 页面尺寸无效"));
        }
        let options = PdfPageRenderOptions::new().map_err(windows_error)?;
        // WinRT uses device-independent units and preserves the aspect ratio when one side is set.
        if size.Width >= size.Height {
            options.SetDestinationWidth(1600).map_err(windows_error)?;
        } else {
            options.SetDestinationHeight(1600).map_err(windows_error)?;
        }
        options
            .SetBitmapEncoderId(BitmapEncoder::PngEncoderId().map_err(windows_error)?)
            .map_err(windows_error)?;

        let output = InMemoryRandomAccessStream::new().map_err(windows_error)?;
        page.RenderWithOptionsToStreamAsync(&output, &options)
            .and_then(|op| op.join())
            .map_err(windows_error)?;
        let length = output.Size().map_err(windows_error)?;
        if length == 0 || length > 16 * 1024 * 1024 {
            return Err(Error::new("PDF_PREVIEW_FAILED", "PDF 页面图像大小无效"));
        }
        let reader =
            DataReader::CreateDataReader(&output.GetInputStreamAt(0).map_err(windows_error)?)
                .map_err(windows_error)?;
        let loaded = reader
            .LoadAsync(length as u32)
            .and_then(|op| op.join())
            .map_err(windows_error)?;
        if u64::from(loaded) != length {
            return Err(Error::new(
                "PDF_PREVIEW_FAILED",
                "未能完整读取 PDF 页面图像",
            ));
        }
        let mut png = vec![0; length as usize];
        reader.ReadBytes(&mut png).map_err(windows_error)?;
        Ok((count, png))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use research_core::AttachmentAdd;
    use std::{fmt::Write, fs, io::Cursor, path::Path};

    fn two_page_pdf() -> Vec<u8> {
        let first = "1 0 0 rg 30 30 120 90 re f\n";
        let second = "0 0 1 rg 10 20 130 50 re f\n";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 5 0 R >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 150] /Contents 6 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{first}endstream", first.len()),
            format!("<< /Length {} >>\nstream\n{second}endstream", second.len()),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let offset = pdf.len();
        writeln!(pdf, "xref\n0 7\n0000000000 65535 f ").unwrap();
        for object in offsets {
            writeln!(pdf, "{object:010} 00000 n ").unwrap();
        }
        writeln!(
            pdf,
            "trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
        )
        .unwrap();
        pdf.into_bytes()
    }

    fn add_attachment(workspace: &Workspace, source: &Path) -> Uuid {
        let result = workspace
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![source.to_owned()],
                    owner_id: None,
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        serde_json::from_value(result["data"]["results"][0]["id"].clone()).unwrap()
    }

    fn check_raster(png: &[u8], width_to_height: f64, color: [u8; 3]) {
        let mut decoder = png::Decoder::new(Cursor::new(png));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        // One DIP can span several raster pixels depending on the machine's display scaling.
        assert!(frame.width.max(frame.height) >= 1500);
        assert!((f64::from(frame.width) / f64::from(frame.height) - width_to_height).abs() < 0.01);
        let samples = frame.color_type.samples();
        assert!(samples >= 3);
        assert!(
            pixels[..frame.buffer_size()]
                .chunks_exact(samples)
                .any(|pixel| pixel[..3] == color)
        );
    }

    #[test]
    fn renders_verified_workspace_pdf_pages_and_keeps_the_original() {
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("双页样本.pdf");
        let non_pdf = temp.path().join("普通文本.pdf");
        let malformed = temp.path().join("不可解析.pdf");
        let bytes = two_page_pdf();
        fs::write(&input, &bytes).unwrap();
        fs::write(&non_pdf, b"This is a plain text fixture").unwrap();
        fs::write(&malformed, b"%PDF-1.4\nbroken fixture\n").unwrap();
        let workspace = Workspace::create(temp.path().join("科研工作区"), "PDF 样本").unwrap();
        let id = add_attachment(&workspace, &input);
        let wrong_kind = add_attachment(&workspace, &non_pdf);
        let broken = add_attachment(&workspace, &malformed);
        let before = workspace.info().unwrap();
        let asset = workspace.attachment_info(id).unwrap();
        fs::remove_file(&input).unwrap();

        for (page, ratio, color) in [(1, 2.0 / 3.0, [255, 0, 0]), (2, 2.0, [0, 0, 255])] {
            let image = render(&workspace, id, page).unwrap();
            assert_eq!(image.page_count, 2);
            let png = STANDARD
                .decode(
                    image
                        .data_url
                        .strip_prefix("data:image/png;base64,")
                        .unwrap(),
                )
                .unwrap();
            check_raster(&png, ratio, color);
        }
        assert_eq!(
            render(&workspace, id, 0).err().unwrap().code,
            "INVALID_INPUT"
        );
        assert_eq!(
            render(&workspace, id, 3).err().unwrap().code,
            "INVALID_INPUT"
        );
        assert_eq!(
            render(&workspace, wrong_kind, 1).err().unwrap().code,
            "INVALID_INPUT"
        );
        assert_eq!(
            render(&workspace, broken, 1).err().unwrap().code,
            "PDF_PREVIEW_FAILED"
        );
        assert_eq!(workspace.info().unwrap(), before);
        assert_eq!(workspace.attachment_info(id).unwrap(), asset);
        assert!(!workspace.root().join(".workspace/cache/open").exists());
        let export = temp.path().join("另存.pdf");
        workspace.export_attachment(id, &export).unwrap();
        assert_eq!(fs::read(export).unwrap(), bytes);

        fs::write(workspace.root().join(&asset.relative_path), b"%PDF-invalid").unwrap();
        assert_eq!(
            render(&workspace, id, 1).err().unwrap().code,
            "ASSET_UNAVAILABLE"
        );
    }
}
