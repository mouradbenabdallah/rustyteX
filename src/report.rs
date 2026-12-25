// "Report a problem": prepares a text that the user can read, change and send.

use std::fs;

use crate::{egui, theme, App, Dialog};

const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

/// Text without the user's folders, which often contain a name.
fn anonymous(text: &str, private: &[String]) -> String {
    let mut out = text.to_owned();
    for path in private.iter().filter(|p| p.len() > 3) {
        for form in [path.clone(), path.replace('\\', "/")] {
            // Windows does not care about the case of letters.
            let mut from = 0;
            while let Some(at) = out[from..].to_ascii_lowercase().find(&form.to_ascii_lowercase()) {
                out.replace_range(from + at..from + at + form.len(), "…");
                from += at + "…".len();
            }
        }
    }
    out
}

fn for_address(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The page that opens in the browser. GitHub does not accept long addresses.
fn address(text: &str) -> String {
    let mut body = for_address(text);
    if body.len() > 6000 {
        let mut end = text.len().min(1900);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        body = for_address(&text[..end]);
    }
    format!("{ISSUES}?body={body}")
}

impl App {
    pub fn open_report(&mut self) {
        let mut text = format!("{}\n\n\n\n---\n", t!("What did you do, and what happened?"));
        text.push_str(&format!("rustyteX {} on {} ({})\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
        text.push_str(self.tex_version.get().map_or("TeX: unknown", String::as_str));
        text.push('\n');
        // Only what TeX says is wrong, never the lines of the document around it.
        for problem in self.errors.iter().filter(|p| !p.warning).take(8) {
            text.push_str(if problem.raw.is_empty() { &problem.title } else { &problem.raw });
            text.push('\n');
        }
        let crash = crate::store::recovery_folder().map(|f| f.join("crash.txt"));
        if let Some(crash) = crash.and_then(|path| fs::read_to_string(path).ok()) {
            text.push_str(&format!("Last crash: {}\n", crash.trim()));
        }
        let mut private: Vec<String> = self.project.iter().map(|p| p.root.display().to_string()).collect();
        private.extend(["USERPROFILE", "HOME", "USERNAME", "USER"].iter().filter_map(|v| std::env::var(v).ok()));
        self.dialog = Dialog::Report(anonymous(&text, &private));
    }

    /// Returns whether the dialog stays open.
    pub fn report_dialog(&mut self, ctx: &egui::Context, text: &mut String) -> bool {
        let mut keep = true;
        let response = theme::dialog(ctx, "Report").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Report a problem"), 520.0);
            ui.label(t!("This opens a public page on GitHub, where you can read the report again and send it. Remove everything that others should not see."));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(text).desired_rows(12).desired_width(f32::INFINITY));
            });
            ui.add_space(14.0);
            theme::dialog_buttons(ui, |ui| {
                if theme::primary_button(ui, true, t!("Continue on GitHub")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(address(text)));
                    keep = false;
                }
                if ui.button(t!("Copy")).clicked() {
                    ui.ctx().copy_text(text.clone());
                    self.toast(t!("Copied the report"), false);
                }
                keep &= !ui.button(t!("Cancel")).clicked();
            });
        });
        keep && !response.should_close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_leave_out_private_folders() {
        let private = [r"C:\Users\Some One\Thesis".to_owned(), "Some One".to_owned()];
        let text = anonymous("c:/users/some one/thesis/main.tex:3: Bad\nSome One was here, été", &private);
        assert_eq!(text, "…/main.tex:3: Bad\n… was here, été");
        assert!(address("a b&c\n").ends_with("?body=a%20b%26c%0A"));
        assert!(address(&"é".repeat(5000)).len() < 7000 * 2);
    }
}
