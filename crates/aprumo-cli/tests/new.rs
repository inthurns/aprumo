//! `base new`: what it writes compiles, with no edit, and passes `base
//! check` (plan M6, "pronto quando").

use std::path::PathBuf;

use aprumo_cli::new::{Generated, NewError, Template, render};

fn generated() -> Result<Vec<Generated>, NewError> {
    [
        Template::Type {
            name: "Widget".into(),
            group: "widgets".into(),
        },
        Template::Link {
            name: "WidgetTag".into(),
            from: "Widget".into(),
            to: "Widget".into(),
        },
        Template::Operation {
            on: "Widget".into(),
            short: "ping".into(),
            group: "widgets".into(),
        },
        Template::ReadModel {
            name: "widgets_list".into(),
            on: "Widget".into(),
            group: "listing".into(),
            field: "name".into(),
            filter: Some("name".into()),
        },
    ]
    .iter()
    .map(render)
    .collect()
}

#[test]
fn names_are_checked() {
    let bad = Template::Type {
        name: "widget".into(),
        group: "widgets".into(),
    };
    assert_eq!(render(&bad), Err(NewError::BadName("widget".into())));
}

#[test]
fn generated_files_compile_and_pass_check() -> Result<(), Box<dyn std::error::Error>> {
    let files = generated()?;
    // The app: each generated file as a module (as `mod x;` would), the
    // lines `base new` asks to add, a role and the catalog; its main runs
    // `base check` on the generated files themselves.
    // Laid out as a submodule `model` (as in `src/model/`), with the very
    // lines `base new` printed: `mod x;` becomes the file inline.
    let mut model = String::new();
    for file in &files {
        let module = file.file.trim_end_matches(".rs");
        for line in &file.add {
            if line.starts_with("mod ") {
                model.push_str(&format!("mod {module} {{\n{}\n}}\n", file.text));
            } else if line.starts_with("pub use ") {
                model.push_str(&format!("{line}\n"));
            }
        }
    }
    let mut app = format!(
        r#"mod model {{
{model}
aprumo::define_role! {{ keeper: [widgets, admin, listing] }}

aprumo::catalog! {{
    types: [Widget],
    links: [WidgetTag],
    operations: [widget.ping],
    roles: [keeper],
    read_models: [widgets_list],
    role_admin: admin,
}}
}}

"#
    );
    app.push_str("const SOURCES: &[(&str, &str)] = &[\n");
    for file in &files {
        app.push_str(&format!(
            "    (\"src/model/{}\", r##\"{}\"##),\n",
            file.file, file.text
        ));
    }
    app.push_str(
        r#"];

fn main() -> std::process::ExitCode {
    let sources: Vec<(String, String)> =
        SOURCES.iter().map(|(f, t)| ((*f).to_owned(), (*t).to_owned())).collect();
    let findings = aprumo_cli::check::check_sources(&sources, &model::DECLARATIONS, &model::catalog(), None);
    if findings.is_empty() {
        return std::process::ExitCode::SUCCESS;
    }
    for finding in findings {
        eprintln!("{finding}");
    }
    std::process::ExitCode::FAILURE
}
"#,
    );
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("base-new");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("generated_app.rs");
    std::fs::write(&path, app)?;
    trybuild::TestCases::new().pass(&path);
    Ok(())
}
