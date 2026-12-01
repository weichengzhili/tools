use std::path::PathBuf;
use std::process;

use clap::Parser;
use docview::{extract, search};

#[derive(Parser, Debug)]
#[command(
    name = "docview",
    version,
    about = "只读查看 PDF/DOCX 文本并搜索，不修改文档"
)]
struct Args {
    /// 要查看的文档路径（pdf/docx/txt/md）
    file: PathBuf,

    /// 搜索关键词；不传则按行预览
    #[arg(short, long, value_name = "关键词")]
    find: Option<String>,

    /// 搜索时区分大小写
    #[arg(long)]
    case_sensitive: bool,

    /// 搜索结果前后显示的上下文行数
    #[arg(short, long, default_value_t = 0, value_name = "N")]
    context: usize,

    /// 预览模式下最多显示的行数
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("错误: {error}");
        process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let args = Args::parse();

    let text = extract::extract_text(&args.file).map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        println!("文档中没有可提取的文本；扫描版 PDF 或图片型 Word 需要先做 OCR。");
        return Ok(());
    }

    let lines: Vec<String> = text.lines().map(|line| line.trim_end().to_string()).collect();

    match args.find.as_deref() {
        Some(query) => {
            if query.trim().is_empty() {
                return Err("搜索关键词不能为空".to_string());
            }
            let matches = search::search(&lines, query, args.case_sensitive);
            if matches.is_empty() {
                println!("未找到匹配：{query}");
                return Ok(());
            }
            print_matches(&lines, &matches, args.context);
            println!("\n共 {} 行匹配", matches.len());
        }
        None => {
            let limit = args.limit.unwrap_or(lines.len());
            for (index, line) in lines.iter().take(limit).enumerate() {
                println!("{:>5}: {}", index + 1, line);
            }
            if lines.len() > limit {
                println!(
                    "... 省略 {} 行（用 --limit N 调整）",
                    lines.len() - limit
                );
            }
        }
    }

    Ok(())
}

fn print_matches(lines: &[String], matches: &[search::Match<'_>], context: usize) {
    let mut visible = vec![false; lines.len()];
    for item in matches {
        let start = item.line_index.saturating_sub(context);
        let end = (item.line_index + context).min(lines.len().saturating_sub(1));
        for index in start..=end {
            visible[index] = true;
        }
    }

    let mut previous: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        if !visible[index] {
            continue;
        }
        if let Some(previous_index) = previous {
            if index > previous_index + 1 {
                println!("  --");
            }
        }
        println!("{:>5}: {}", index + 1, line);
        previous = Some(index);
    }
}
