use std::io;

use gpui::BackgroundExecutor;

pub fn text(value: Option<&str>) -> String {
    let value = value.unwrap_or_default();
    let prefix = if value.trim_start().starts_with(['=', '+', '-', '@']) {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

pub async fn save(
    suggested_name: &str,
    csv: String,
    executor: BackgroundExecutor,
) -> Option<io::Result<()>> {
    let file = rfd::AsyncFileDialog::new()
        .set_file_name(suggested_name)
        .add_filter("CSV", &["csv"])
        .save_file()
        .await?;
    let path = file.path().to_path_buf();
    Some(
        executor
            .spawn(async move { std::fs::write(path, csv) })
            .await,
    )
}
