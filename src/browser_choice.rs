//! Decides which browser shows the TV, asking the first time and remembering the answer.

use std::{
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};

use crate::{config::Config, platform};

/// Returns the configured browser, else the saved one, else whichever the user picks.
/// With `ask`, goes straight to asking.
pub fn select(config: &Config, ask: bool) -> Result<String> {
    let installed = platform::installed_browsers();
    let path = config.profile_dir()?.join("last-browser");
    if !ask {
        if let Some(browser) = &config.browser {
            return Ok(browser.clone());
        }
        if let Some(browser) = saved(&path, &installed) {
            println!("Using {browser}. To change it, run iris run --choose-browser.");
            return Ok(browser.to_owned());
        }
    }

    ensure!(
        !installed.is_empty(),
        "no supported browser found; Iris needs a Chromium browser such as Chrome or Opera"
    );
    ensure!(
        io::stdin().is_terminal(),
        "set browser in the config file when running without a terminal"
    );
    let browser = prompt(&installed, io::stdin().lock(), io::stdout())?;
    platform::write_private(&path, browser)
        .with_context(|| format!("could not save {}", path.display()))?;
    Ok(browser.to_owned())
}

/// The saved browser, if it's still installed.
fn saved<'a>(path: &Path, installed: &[&'a str]) -> Option<&'a str> {
    let saved = fs::read_to_string(path).ok()?;
    installed
        .iter()
        .copied()
        .find(|&browser| browser == saved.trim())
}

fn prompt<'a>(
    browsers: &[&'a str],
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<&'a str> {
    writeln!(output, "Open a TV session in which browser?")?;
    for (number, name) in (1..).zip(browsers) {
        writeln!(output, "  {number}. {name}")?;
    }
    loop {
        write!(output, "Choose a number [1]: ")?;
        output.flush()?;
        let mut answer = String::new();
        if input.read_line(&mut answer)? == 0 {
            bail!("no browser chosen");
        }
        if let Some(browser) = pick(browsers, answer.trim()) {
            return Ok(browser);
        }
        writeln!(output, "Enter a number from 1 to {}.", browsers.len())?;
    }
}

/// Finds a browser by its number in the list, counting from 1. No answer means the first.
fn pick<'a>(browsers: &[&'a str], answer: &str) -> Option<&'a str> {
    if answer.is_empty() {
        return browsers.first().copied();
    }
    let index = answer.parse::<usize>().ok()?.checked_sub(1)?;
    browsers.get(index).copied()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const INSTALLED: [&str; 2] = ["Google Chrome", "Opera GX"];

    #[test]
    fn saved_browser_is_used_only_while_installed() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("last-browser");
        assert_eq!(saved(&path, &INSTALLED), None);
        platform::write_private(&path, "Opera GX").unwrap();
        assert_eq!(saved(&path, &INSTALLED), Some("Opera GX"));
        assert_eq!(saved(&path, &["Google Chrome"]), None);
    }

    #[test]
    fn a_browser_is_picked_by_number_and_the_first_by_default() {
        for (answers, expected) in [
            ("\n", "Google Chrome"),
            ("1\n", "Google Chrome"),
            (" 2 \n", "Opera GX"),
        ] {
            let browser = prompt(&INSTALLED, answers.as_bytes(), io::sink()).unwrap();
            assert_eq!(browser, expected, "{answers:?}");
        }
    }

    #[test]
    fn the_question_is_repeated_until_the_answer_is_on_the_list() {
        let mut output = Vec::new();
        let browser = prompt(&INSTALLED, "0\n3\nopera\n2\n".as_bytes(), &mut output).unwrap();
        assert_eq!(browser, "Opera GX");
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("  2. Opera GX\n"));
        assert_eq!(output.matches("Enter a number from 1 to 2.").count(), 3);
    }

    #[test]
    fn giving_no_answer_is_an_error() {
        let error = prompt(&INSTALLED, io::empty(), io::sink()).unwrap_err();
        assert_eq!(error.to_string(), "no browser chosen");
    }
}
