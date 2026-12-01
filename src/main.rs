use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use askama::Template;
use base64::{Engine, engine::general_purpose::STANDARD};
use headless_chrome::{Browser, LaunchOptions, types::PrintToPdfOptions};
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, html};

const TEMPLATE_NAME: &str = "YYYY-MM-DD Titulo.md";
const FIELDS: [(&str, &str); 6] = [
    ("proyecto", "Proyecto"),
    ("sprint", "Sprint"),
    ("tarea", "Tarea"),
    ("responsable", "Responsable"),
    ("fecha_entrega", "Fecha de entrega"),
    ("version", "Versión de la entrega"),
];

const MARGIN_BOX: &str = "width:100%;font-size:7.5px;color:#5c6b8f;padding:0 20mm;display:flex;justify-content:space-between;font-family:Inter,sans-serif";

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn font_faces(fonts_dir: &Path) -> String {
    let faces = [
        ("Inter-VariableFont_opsz,wght.ttf", "normal"),
        ("Inter-Italic-VariableFont_opsz,wght.ttf", "italic"),
    ];

    faces
        .iter()
        .filter_map(|(file, style)| {
            let data = fs::read(fonts_dir.join(file)).ok()?;
            Some(format!(
                "@font-face {{ font-family: \"Inter\"; font-style: {style}; font-weight: 100 900; src: url(data:font/ttf;base64,{}) format(\"truetype\"); }}",
                STANDARD.encode(data)
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn delivery_date(file_name: &str) -> Option<String> {
    let b = file_name.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    if b.len() > 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && (b[10] == b' ' || b[10] == b'_')
    {
        Some(format!(
            "{}/{}/{}",
            &file_name[8..10],
            &file_name[5..7],
            &file_name[0..4]
        ))
    } else {
        None
    }
}

fn parse_front_matter(source: &str) -> (HashMap<String, String>, &str) {
    let mut data = HashMap::new();
    let Some(rest) = source
        .strip_prefix("---\r\n")
        .or_else(|| source.strip_prefix("---\n"))
    else {
        return (data, source);
    };

    let mut offset = 0;

    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let trimmed = line.trim_end_matches(['\r', '\n']);

        if trimmed == "---" {
            return (data, &rest[offset..]);
        }

        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };

        let value = value.trim();

        let value = if value.starts_with('"') {
            serde_json::from_str::<String>(value)
                .unwrap_or_else(|_| value.trim_matches('"').to_string())
        } else {
            value.to_string()
        };

        data.insert(key.trim().to_string(), value);
    }

    (HashMap::new(), source)
}

#[derive(Template)]
#[template(path = "report.html")]
struct Report<'a> {
    title: &'a str,
    project: &'a str,
    heading: &'a str,
    rows: Vec<(&'a str, &'a str)>,
    fonts: &'a str,
    content: String,
}

fn load_image(md_dir: &Path, src: &str) -> Option<String> {
    let rel = Path::new(src.strip_prefix("images/").unwrap_or(src));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let path = md_dir.join("images").join(rel);
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    let data = fs::read(path).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(data)))
}

fn is_external(src: &str) -> bool {
    src.contains("://") || src.starts_with("data:") || src.starts_with("//")
}

fn render_html(
    data: &HashMap<String, String>,
    body: &str,
    fonts: &str,
    md_dir: &Path,
    name: &str,
) -> Result<String> {
    let get = |k: &str| data.get(k).map(String::as_str).unwrap_or("");
    let rows = FIELDS
        .iter()
        .filter(|(k, _)| *k != "proyecto")
        .map(|(k, label)| (*label, get(k)))
        .collect();

    let mut content = String::new();
    html::push_html(
        &mut content,
        Parser::new_ext(
            body,
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
        )
        .map(|event| match event {
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) if !is_external(&dest_url) => {
                let dest_url = load_image(md_dir, &dest_url).map_or_else(
                    || {
                        eprintln!("Aviso: {name}: imagen no encontrada en images/: {dest_url}");
                        dest_url.clone()
                    },
                    CowStr::from,
                );
                Event::Start(Tag::Image {
                    link_type,
                    dest_url,
                    title,
                    id,
                })
            }
            other => other,
        }),
    );

    let tarea = Some(get("tarea")).filter(|s| !s.is_empty());
    Ok(Report {
        title: tarea.unwrap_or("Informe"),
        project: get("proyecto"),
        heading: tarea.unwrap_or("Informe de entrega"),
        rows,
        fonts,
        content,
    }
    .render()?)
}

fn build(md_dir: &Path, out_dir: &Path) -> Result<()> {
    let mut sources: Vec<String> = fs::read_dir(md_dir)
        .with_context(|| format!("no se puede leer {}", md_dir.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".md") && n != TEMPLATE_NAME)
        .collect();
    sources.sort();
    if sources.is_empty() {
        println!("No hay informes en {}.", md_dir.display());
        return Ok(());
    }

    fs::create_dir_all(out_dir)?;
    let fonts = font_faces(Path::new("assets/fonts"));

    let margin_style = format!("<style>{fonts}</style>");

    let no_sandbox = std::env::var("REPORT_NO_SANDBOX").is_ok_and(|v| v == "1");
    let browser = Browser::new(LaunchOptions {
        headless: true,
        sandbox: !no_sandbox,
        path: std::env::var_os("CHROME_PATH").map(PathBuf::from),
        ..Default::default()
    })
    .context("no se puede iniciar Chromium (¿CHROME_PATH?)")?;
    let tab = browser.new_tab()?;

    let tmp = std::env::temp_dir().join(format!("mdpdf-{}", std::process::id()));
    fs::create_dir_all(&tmp)?;

    for name in sources {
        let source = fs::read_to_string(md_dir.join(&name))?;
        let (mut data, body) = parse_front_matter(&source);

        let missing: Vec<&str> = FIELDS
            .iter()
            .filter(|(k, _)| *k != "fecha_entrega" && data.get(*k).is_none_or(|v| v.is_empty()))
            .map(|(k, _)| *k)
            .collect();
        if !missing.is_empty() {
            eprintln!(
                "Aviso: {name} no tiene {} en el encabezado.",
                missing.join(", ")
            );
        }
        let date = delivery_date(&name);
        if date.is_none() {
            eprintln!(
                "Aviso: {name} no empieza por YYYY-MM-DD; no se puede obtener la fecha de entrega."
            );
        }
        data.insert("fecha_entrega".into(), date.unwrap_or_default());
        let get = |k: &str| escape_html(data.get(k).map(String::as_str).unwrap_or(""));

        let html_path = tmp.join("report.html");
        fs::write(&html_path, render_html(&data, body, &fonts, md_dir, &name)?)?;
        tab.navigate_to(&format!("file://{}", html_path.display()))?
            .wait_until_navigated()?;

        let pdf = tab.print_to_pdf(Some(PrintToPdfOptions {
            paper_width: Some(8.27),
            paper_height: Some(11.69),
            print_background: Some(true),
            margin_top: Some(22.0 / 25.4),
            margin_bottom: Some(22.0 / 25.4),
            margin_left: Some(20.0 / 25.4),
            margin_right: Some(20.0 / 25.4),
            display_header_footer: Some(true),
            header_template: Some(format!(
                r#"{margin_style}<div style="{MARGIN_BOX}"><span>{}</span><span>{}</span></div>"#,
                get("proyecto"),
                get("version")
            )),
            footer_template: Some(format!(
                r#"{margin_style}<div style="{MARGIN_BOX}"><span>{} · {}</span><span><span class="pageNumber"></span> / <span class="totalPages"></span></span></div>"#,
                get("responsable"),
                get("fecha_entrega")
            )),
            ..Default::default()
        }))?;

        let stem = Path::new(&name).file_stem().unwrap_or(OsStr::new("report"));
        let pdf_path = out_dir.join(stem).with_extension("pdf");
        fs::write(&pdf_path, pdf)?;
        println!("Generado {}", pdf_path.display());
    }
    let _ = fs::remove_dir_all(&tmp);
    Ok(())
}

fn main() -> Result<()> {
    let mut out = std::env::temp_dir().join("reports");
    let mut md = PathBuf::from("md");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().context("--out requiere un directorio")?.into(),
            "--md" => md = args.next().context("--md requiere un directorio")?.into(),
            other => anyhow::bail!("argumento desconocido: {other}"),
        }
    }
    build(&md, &out)
}
