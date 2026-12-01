use std::fmt;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use docx_rs::{
    DocumentChild, InsertChild, Paragraph, ParagraphChild, ReadDocxOptions, Run, RunChild,
    StructuredDataTagChild, TableCellContent, TableChild, TableRowChild,
};

#[derive(Debug)]
pub enum ExtractError {
    Io(std::io::Error),
    Unsupported(String),
    Pdf(String),
    Docx(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "读取文件失败: {e}"),
            Self::Unsupported(msg) => write!(f, "{msg}"),
            Self::Pdf(msg) => write!(f, "PDF 解析失败: {msg}"),
            Self::Docx(msg) => write!(f, "DOCX 解析失败: {msg}"),
        }
    }
}

impl From<std::io::Error> for ExtractError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

pub fn is_supported_path(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "pdf" | "docx" | "txt" | "md")
}

pub fn extract_text(path: &Path) -> Result<String, ExtractError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "pdf" => extract_pdf_file(path),
        "docx" => extract_docx_file(path),
        "txt" | "md" => fs::read_to_string(path).map_err(Into::into),
        "doc" => Err(ExtractError::Unsupported(
            "不支持旧版 .doc，请先用 Word 另存为 .docx".to_string(),
        )),
        "" => Err(ExtractError::Unsupported(
            "文件没有扩展名；支持 pdf/docx/txt/md".to_string(),
        )),
        other => Err(ExtractError::Unsupported(format!(
            "不支持的扩展名 .{other}；支持 pdf/docx/txt/md"
        ))),
    }
}

const PDF_PANIC_MESSAGE: &str =
    "PDF 内部结构不受支持（例如 ExtGState），已阻止崩溃；可尝试另存为简化 PDF";

fn guard_pdf_panic<R, E: ToString>(parse: impl FnOnce() -> Result<R, E>) -> Result<R, ExtractError> {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let result = panic::catch_unwind(AssertUnwindSafe(parse));
    panic::set_hook(hook);

    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(ExtractError::Pdf(error.to_string())),
        Err(_) => Err(ExtractError::Pdf(PDF_PANIC_MESSAGE.to_string())),
    }
}

pub fn extract_pdf_file(path: &Path) -> Result<String, ExtractError> {
    let text = guard_pdf_panic(|| pdf_extract::extract_text(path))?;
    Ok(normalize_text(&text))
}

pub fn extract_pdf_bytes(bytes: &[u8]) -> Result<String, ExtractError> {
    let text = guard_pdf_panic(|| pdf_extract::extract_text_from_mem(bytes))?;
    Ok(normalize_text(&text))
}

pub fn extract_docx_file(path: &Path) -> Result<String, ExtractError> {
    extract_docx_bytes(&fs::read(path)?)
}

pub fn extract_docx_bytes(bytes: &[u8]) -> Result<String, ExtractError> {
    let options = ReadDocxOptions::default().with_image_previews(false);
    let docx = docx_rs::read_docx_with_options(bytes, options)
        .map_err(|e| ExtractError::Docx(e.to_string()))?;

    let mut raw = String::new();
    for child in &docx.document.children {
        collect_document_child(child, &mut raw);
    }
    Ok(normalize_text(&raw))
}

fn collect_document_child(child: &DocumentChild, out: &mut String) {
    match child {
        DocumentChild::Paragraph(paragraph) => {
            out.push_str(&paragraph_text(paragraph));
            out.push('\n');
        }
        DocumentChild::Table(table) => collect_table(table, out),
        DocumentChild::StructuredDataTag(tag) => {
            for item in &tag.children {
                match item {
                    StructuredDataTagChild::Run(run) => collect_run(run, out),
                    StructuredDataTagChild::Paragraph(paragraph) => {
                        out.push_str(&paragraph_text(paragraph));
                        out.push('\n');
                    }
                    StructuredDataTagChild::Table(table) => collect_table(table, out),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn paragraph_text(paragraph: &Paragraph) -> String {
    let mut out = String::new();
    for child in &paragraph.children {
        match child {
            ParagraphChild::Run(run) => collect_run(run, &mut out),
            ParagraphChild::Insert(insert) => {
                for item in &insert.children {
                    if let InsertChild::Run(run) = item {
                        collect_run(run, &mut out);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn collect_run(run: &Run, out: &mut String) {
    for child in &run.children {
        match child {
            RunChild::Text(text) => out.push_str(&text.text),
            RunChild::Tab(_) => out.push('\t'),
            RunChild::Break(_) | RunChild::CarriageReturn(_) => out.push('\n'),
            _ => {}
        }
    }
}

fn collect_table(table: &docx_rs::Table, out: &mut String) {
    for row_item in &table.rows {
        let TableChild::TableRow(row) = row_item;
        for cell_item in &row.cells {
            let TableRowChild::TableCell(cell) = cell_item;
            for content in &cell.children {
                match content {
                    TableCellContent::Paragraph(paragraph) => {
                        out.push_str(&paragraph_text(paragraph));
                    }
                    TableCellContent::Table(nested) => collect_table(nested, out),
                    TableCellContent::StructuredDataTag(tag) => {
                        for item in &tag.children {
                            match item {
                                StructuredDataTagChild::Paragraph(paragraph) => {
                                    out.push_str(&paragraph_text(paragraph));
                                }
                                StructuredDataTagChild::Table(nested) => {
                                    collect_table(nested, out);
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            out.push('\t');
        }
        out.push('\n');
    }
}

fn normalize_text(input: &str) -> String {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut previous_was_newline = false;
    for ch in normalized.chars() {
        if ch == '\n' {
            if previous_was_newline {
                continue;
            }
            previous_was_newline = true;
        } else {
            previous_was_newline = false;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use docx_rs::Docx;

    use super::*;

    #[test]
    fn extracts_text_from_docx_bytes() {
        let mut cursor = Cursor::new(Vec::new());
        Docx::new()
            .add_paragraph(
                Paragraph::new().add_run(Run::new().add_text("Hello DOCX viewer")),
            )
            .add_paragraph(
                Paragraph::new().add_run(Run::new().add_text("Second paragraph")),
            )
            .pack(&mut cursor)
            .expect("pack docx");

        let text = extract_docx_bytes(&cursor.into_inner()).expect("extract docx");
        assert!(text.contains("Hello DOCX viewer"));
        assert!(text.contains("Second paragraph"));
    }

    #[test]
    fn malformed_pdf_returns_error_instead_of_panicking() {
        let result = extract_pdf_bytes(b"%PDF-1.4 broken object");
        assert!(result.is_err());
    }

    #[test]
    fn extracts_text_from_pdf_bytes() {
        let bytes = minimal_pdf("Hello PDF viewer");
        let text = extract_pdf_bytes(&bytes).expect("extract pdf");
        assert!(text.contains("Hello PDF viewer"));
    }

    fn minimal_pdf(content: &str) -> Vec<u8> {
        let escaped = content
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        let stream = format!("BT /F1 12 Tf 72 720 Td ({escaped}) Tj ET\n");
        let objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
                .to_string()
                + "/Resources << /Font << /F1 5 0 R >> >> >>",
            format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];

        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{}\nendobj\n", index + 1, object));
        }

        let xref_offset = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        pdf.push_str("0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        ));
        pdf.into_bytes()
    }
}
