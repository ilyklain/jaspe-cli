use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use anyhow::Result;
use console::{Color, Emoji, Style, measure_text_width};
use dialoguer::theme::ColorfulTheme;
use dialoguer::{Confirm, Input, Select};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use jaspe_template::{Prompter, TemplateError, TemplateResult};
use jaspe_utils::error::{Cancelled, UsageError};
use serde::Serialize;

const ACCENT: Color = Color::Color256(167);

static TICK: Emoji<'_, '_> = Emoji("✔", "ok");
static CROSS: Emoji<'_, '_> = Emoji("✖", "x");
static WARN: Emoji<'_, '_> = Emoji("▲", "!");
static ARROW: Emoji<'_, '_> = Emoji("›", ">");
static BULLET: Emoji<'_, '_> = Emoji("•", "-");

#[derive(Debug, Clone, Copy)]
pub struct UiOptions {
    pub quiet: bool,
    pub verbose: u8,
    pub json: bool,
    pub interactive: bool,
    pub color: bool,
}

#[derive(Debug, Clone)]
pub struct Ui {
    options: UiOptions,
    accent: Style,
    dim: Style,
    bold: Style,
    good: Style,
    warn: Style,
    bad: Style,
}

pub fn detect_interactive(requested_off: bool) -> bool {
    !requested_off
        && io::stdin().is_terminal()
        && io::stderr().is_terminal()
        && std::env::var_os("CI").is_none_or(|v| v.is_empty())
}

pub fn detect_color(no_color_flag: bool, configured: jaspe_config::global::ColorChoice) -> bool {
    use jaspe_config::global::ColorChoice;
    if no_color_flag || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    match configured {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            if std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0") {
                return true;
            }
            io::stdout().is_terminal() && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
        }
    }
}

impl Ui {
    pub fn new(options: UiOptions) -> Self {
        console::set_colors_enabled(options.color);
        console::set_colors_enabled_stderr(options.color);
        Self {
            options,
            accent: Style::new().fg(ACCENT).bold(),
            dim: Style::new().dim(),
            bold: Style::new().bold(),
            good: Style::new().green(),
            warn: Style::new().yellow(),
            bad: Style::new().red().bold(),
        }
    }

    pub fn is_json(&self) -> bool {
        self.options.json
    }

    pub fn is_quiet(&self) -> bool {
        self.options.quiet
    }

    pub fn is_interactive(&self) -> bool {
        self.options.interactive
    }

    pub fn verbosity(&self) -> u8 {
        self.options.verbose
    }

    pub fn color(&self) -> bool {
        self.options.color
    }

    pub fn accent(&self, text: impl std::fmt::Display) -> String {
        self.accent.apply_to(text).to_string()
    }

    pub fn dim(&self, text: impl std::fmt::Display) -> String {
        self.dim.apply_to(text).to_string()
    }

    pub fn bold(&self, text: impl std::fmt::Display) -> String {
        self.bold.apply_to(text).to_string()
    }

    pub fn good(&self, text: impl std::fmt::Display) -> String {
        self.good.apply_to(text).to_string()
    }

    pub fn warn_text(&self, text: impl std::fmt::Display) -> String {
        self.warn.apply_to(text).to_string()
    }

    pub fn bad(&self, text: impl std::fmt::Display) -> String {
        self.bad.apply_to(text).to_string()
    }

    pub fn print(&self, text: impl std::fmt::Display) {
        let _ = writeln!(io::stdout(), "{text}");
    }

    pub fn line(&self, text: impl std::fmt::Display) {
        if !self.options.quiet && !self.options.json {
            self.print(text);
        }
    }

    pub fn blank(&self) {
        self.line("");
    }

    fn eprint(&self, text: impl std::fmt::Display) {
        let _ = writeln!(io::stderr(), "{text}");
    }

    pub fn header(&self, subtitle: &str) {
        if self.options.quiet || self.options.json {
            return;
        }
        self.print(self.accent("JASPE CLI"));
        self.print(self.dim(subtitle));
        self.print("");
    }

    pub fn section(&self, title: &str) {
        self.line(self.bold(title));
    }

    pub fn kv(&self, rows: &[(&str, String)]) {
        self.kv_indented(rows, 0);
    }

    pub fn kv_indented(&self, rows: &[(&str, String)], indent: usize) {
        let width = rows
            .iter()
            .map(|(k, _)| measure_text_width(k))
            .max()
            .unwrap_or(0);
        for (key, value) in rows {
            let pad = " ".repeat(width.saturating_sub(measure_text_width(key)) + 3);
            self.line(format!(
                "{}{}{}{}",
                " ".repeat(indent),
                self.dim(key),
                pad,
                value
            ));
        }
    }

    pub fn table(&self, headers: &[&str], rows: &[Vec<String>]) {
        let mut widths: Vec<usize> = headers.iter().map(|h| measure_text_width(h)).collect();
        for row in rows {
            for (index, cell) in row.iter().enumerate() {
                if let Some(width) = widths.get_mut(index) {
                    *width = (*width).max(measure_text_width(cell));
                }
            }
        }
        let render = |cells: Vec<String>, styled: bool| {
            let mut line = String::new();
            for (index, cell) in cells.iter().enumerate() {
                let pad = widths[index].saturating_sub(measure_text_width(cell));
                let text = if styled { self.dim(cell) } else { cell.clone() };
                line.push_str(&text);
                if index + 1 < cells.len() {
                    line.push_str(&" ".repeat(pad + 3));
                }
            }
            line
        };
        self.line(render(
            headers.iter().map(|h| h.to_uppercase()).collect(),
            true,
        ));
        for row in rows {
            self.line(render(row.clone(), false));
        }
    }

    pub fn bullets(&self, items: &[String]) {
        for item in items {
            self.line(format!("  {} {item}", self.dim(BULLET)));
        }
    }

    pub fn ok(&self, message: impl std::fmt::Display) {
        if !self.options.quiet && !self.options.json {
            self.eprint(format!("{} {message}", self.good(TICK)));
        }
    }

    pub fn step(&self, message: impl std::fmt::Display) {
        if !self.options.quiet && !self.options.json {
            self.eprint(format!("{} {message}", self.accent(ARROW)));
        }
    }

    pub fn note(&self, message: impl std::fmt::Display) {
        if !self.options.quiet && !self.options.json {
            self.eprint(self.dim(message));
        }
    }

    pub fn warn(&self, message: impl std::fmt::Display) {
        if !self.options.quiet || self.options.verbose > 0 {
            self.eprint(format!("{} {message}", self.warn_text(WARN)));
        }
    }

    pub fn hint(&self, message: impl std::fmt::Display) {
        if !self.options.quiet {
            self.eprint(format!("  {} {message}", self.dim("hint:")));
        }
    }

    pub fn debug(&self, message: impl std::fmt::Display) {
        if self.options.verbose > 0 {
            self.eprint(self.dim(format!("[debug] {message}")));
        }
    }

    pub fn error(&self, message: impl std::fmt::Display) {
        self.eprint(format!("{} {message}", self.bad(CROSS)));
    }

    pub fn fail_mark(&self) -> String {
        self.bad(CROSS)
    }

    pub fn ok_mark(&self) -> String {
        self.good(TICK)
    }

    pub fn warn_mark(&self) -> String {
        self.warn_text(WARN)
    }

    pub fn json<T: Serialize>(&self, value: &T) -> Result<()> {
        let text = serde_json::to_string_pretty(value)?;
        self.print(text);
        Ok(())
    }

    pub fn spinner(&self, message: impl Into<String>) -> Spinner {
        let message = message.into();
        let animated = self.options.interactive
            && !self.options.quiet
            && !self.options.json
            && io::stderr().is_terminal();
        if !animated {
            if self.options.verbose > 0 {
                self.step(&message);
            }
            return Spinner { bar: None };
        }
        let bar = ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr());
        bar.set_style(
            ProgressStyle::with_template("{spinner:.red} {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_spinner())
                .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✔"]),
        );
        bar.set_message(message);
        bar.enable_steady_tick(Duration::from_millis(80));
        Spinner { bar: Some(bar) }
    }

    pub fn confirm(&self, prompt: &str, default: bool, assume_yes: bool) -> Result<bool> {
        if assume_yes {
            return Ok(true);
        }
        if !self.options.interactive {
            return Err(UsageError::new(format!("{prompt} requires confirmation"))
                .with_hint("pass --yes to confirm without a prompt")
                .into());
        }
        Confirm::with_theme(&self.theme())
            .with_prompt(prompt)
            .default(default)
            .interact()
            .map_err(|err| prompt_error(&err))
    }

    pub fn theme(&self) -> ColorfulTheme {
        ColorfulTheme::default()
    }
}

fn prompt_error(err: &dialoguer::Error) -> anyhow::Error {
    let dialoguer::Error::IO(io_err) = err;
    if io_err.kind() == io::ErrorKind::Interrupted || io_err.kind() == io::ErrorKind::UnexpectedEof
    {
        Cancelled.into()
    } else {
        anyhow::anyhow!("the prompt failed: {io_err}")
    }
}

pub struct Spinner {
    bar: Option<ProgressBar>,
}

impl Spinner {
    pub fn message(&self, message: impl Into<String>) {
        if let Some(bar) = &self.bar {
            bar.set_message(message.into());
        }
    }

    pub fn clear(self) {
        if let Some(bar) = &self.bar {
            bar.finish_and_clear();
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        if let Some(bar) = &self.bar {
            bar.finish_and_clear();
        }
    }
}

pub struct TerminalPrompter<'a> {
    ui: &'a Ui,
}

impl<'a> TerminalPrompter<'a> {
    pub fn new(ui: &'a Ui) -> Self {
        Self { ui }
    }
}

fn template_cancel(err: &dialoguer::Error) -> TemplateError {
    let dialoguer::Error::IO(io_err) = err;
    if io_err.kind() == io::ErrorKind::Interrupted || io_err.kind() == io::ErrorKind::UnexpectedEof
    {
        TemplateError::Cancelled
    } else {
        TemplateError::Variable {
            name: String::new(),
            message: format!("the prompt failed: {io_err}"),
        }
    }
}

impl Prompter for TerminalPrompter<'_> {
    fn text(
        &mut self,
        prompt: &str,
        default: Option<&str>,
        validate: &dyn Fn(&str) -> Result<(), String>,
    ) -> TemplateResult<String> {
        let theme = self.ui.theme();
        let mut input = Input::<String>::with_theme(&theme)
            .with_prompt(prompt)
            .allow_empty(true);
        if let Some(default) = default.filter(|d| !d.is_empty()) {
            input = input.default(default.to_string());
        }
        input
            .validate_with(|text: &String| validate(text))
            .interact_text()
            .map_err(|err| template_cancel(&err))
    }

    fn confirm(&mut self, prompt: &str, default: bool) -> TemplateResult<bool> {
        Confirm::with_theme(&self.ui.theme())
            .with_prompt(prompt)
            .default(default)
            .interact()
            .map_err(|err| template_cancel(&err))
    }

    fn choose(
        &mut self,
        prompt: &str,
        choices: &[String],
        default: Option<usize>,
    ) -> TemplateResult<String> {
        let index = Select::with_theme(&self.ui.theme())
            .with_prompt(prompt)
            .items(choices)
            .default(default.unwrap_or(0))
            .interact()
            .map_err(|err| template_cancel(&err))?;
        Ok(choices[index].clone())
    }
}
