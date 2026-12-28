//! Things made from the font outside it: bitmap fonts, a copy installed for testing, and a
//! printed proof. They change nothing in the project.

use crate::export::{Done, Order};
use crate::model::FontProject;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const ACTIONS: [&str; 4] = ["export_bdf", "install_test", "uninstall_test", "print_proof"];

/// Run one of [`ACTIONS`]. Files without a folder of their own go under `dir`.
pub fn run(p: &FontProject, id: &str, text: &str, master: &str, dir: &Path) -> Result<Done, String> {
    match id {
        "export_bdf" => crate::bdf::export(p, text, master, dir),
        "install_test" => install(p, text, master, &font_folder()?),
        "uninstall_test" => uninstall(&font_folder()?),
        "print_proof" => print(p, text, master, &print_command()?),
        _ => Err(format!("`{}` writes nothing", id)),
    }
}

/// `words in=Master`: the words, and the master, which must be there.
pub(crate) fn master_of(p: &FontProject, text: &str, master: &str) -> Result<(String, String), String> {
    let (words, master) = match text.find("in=").filter(|i| *i == 0 || text[..*i].ends_with(' ')) {
        Some(i) => (&text[..i], text[i + 3..].trim()),
        None => (text, master),
    };
    if !p.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{}`", master));
    }
    Ok((words.trim().to_string(), master.to_string()))
}

// =============================================================================
// Install for testing
// =============================================================================

/// Our own folder inside the font folder, and the list of what we put there.
const OURS: &str = "glyphforge-test";
const LIST: &str = "installed.txt";

/// The user's font folder, or `GLYPHFORGE_FONT_DIR`.
fn font_folder() -> Result<PathBuf, String> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = env("GLYPHFORGE_FONT_DIR") {
        return Ok(d);
    }
    // Tests never reach the real folder.
    if cfg!(test) {
        return Ok(std::env::temp_dir().join(format!("gf-test-fonts-{}", std::process::id())));
    }
    if cfg!(target_os = "windows") {
        return Err("cannot install on Windows, where a copied file is not enough: export the font and install it from Explorer, or set GLYPHFORGE_FONT_DIR".into());
    }
    let home = env("HOME").ok_or("cannot find your home folder: set GLYPHFORGE_FONT_DIR")?;
    Ok(if cfg!(target_os = "macos") { home.join("Library/Fonts") } else { env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("fonts") })
}

fn listed(folder: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(folder.join(LIST)).unwrap_or_default();
    // Only plain names of our own folder are ever touched.
    text.lines().filter(|l| ours(l)).map(String::from).collect()
}

/// A name that stays in the folder and can be listed.
fn ours(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\n', '\r']) && name != LIST
}

/// `[all|variable] in=master`: build TrueType fonts and copy them into the font folder.
fn install(p: &FontProject, text: &str, master: &str, fonts: &Path) -> Result<Done, String> {
    let (what, master) = master_of(p, text, master)?;
    let folder = fonts.join(OURS);
    let staging = folder.join(format!(".new-{}", std::process::id()));
    let order = match what.as_str() {
        "" => Order::Font { format: "ttf".into(), master, dir: staging.clone() },
        "variable" | "vf" => Order::Font { format: "vf".into(), master, dir: staging.clone() },
        "all" => Order::Instances { dir: staging.clone() },
        other => return Err(format!("needs nothing, `all` or `variable`, not `{}`", other)),
    };
    let fail = |e: std::io::Error| format!("cannot write into {}: {}", folder.display(), e);
    std::fs::create_dir_all(&staging).map_err(fail)?;
    let done = (|| {
        let made = order.run(p)?;
        let mut list = listed(&folder);
        let names: Vec<(PathBuf, String, usize)> = made.files.iter().filter_map(|(f, n)| Some((f.clone(), f.file_name()?.to_str()?.to_string(), *n))).collect();
        if let Some((_, name, _)) = names.iter().find(|(_, name, _)| folder.join(name).exists() && !list.contains(name)) {
            return Err(format!("cannot install: {} is there already and was not put there by GlyphForge", folder.join(name).display()));
        }
        if names.iter().any(|n| !ours(&n.1)) {
            return Err("cannot install: the family name does not make a usable file name".into());
        }
        // Listed before they are moved, so that nothing stays behind unknown.
        list.extend(names.iter().map(|n| n.1.clone()));
        list.sort();
        list.dedup();
        crate::export::write_file(&folder.join(LIST), (list.join("\n") + "\n").as_bytes())?;
        let mut done = Done { files: Vec::new(), notes: made.notes };
        for (from, name, size) in names {
            std::fs::rename(&from, folder.join(&name)).map_err(fail)?;
            done.files.push((folder.join(name), size));
        }
        done.notes.push("Installed for testing: restart programs that do not show the font yet; uninstall_test removes it".into());
        Ok(done)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    if done.is_err() {
        let _ = std::fs::remove_dir(&folder);
    }
    done
}

fn uninstall(fonts: &Path) -> Result<Done, String> {
    let folder = fonts.join(OURS);
    let list = listed(&folder);
    let mut removed = Vec::new();
    for name in list {
        match std::fs::remove_file(folder.join(&name)) {
            Ok(()) => removed.push(name),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove {}: {}", folder.join(&name).display(), e)),
        }
    }
    let _ = std::fs::remove_file(folder.join(LIST));
    let _ = std::fs::remove_dir(&folder);
    let said = if removed.is_empty() { "No test fonts were installed".into() } else { format!("Removed the test fonts {}", removed.join(", ")) };
    Ok(Done { files: Vec::new(), notes: vec![said] })
}

// =============================================================================
// Printing
// =============================================================================

/// The print command: `GLYPHFORGE_PRINT_COMMAND` (words split at spaces), else `lp`.
fn print_command() -> Result<Vec<String>, String> {
    let own: Vec<String> = std::env::var("GLYPHFORGE_PRINT_COMMAND").unwrap_or_default().split_whitespace().map(String::from).collect();
    if !own.is_empty() {
        return Ok(own);
    }
    // Tests never print.
    if cfg!(test) {
        return Err("cannot print from a test".into());
    }
    if cfg!(target_os = "windows") {
        return Err("cannot print on Windows: make a PDF with proof_pdf and print that, or set GLYPHFORGE_PRINT_COMMAND".into());
    }
    Ok(vec!["lp".into()])
}

/// `size options in=master | text`: the PDF proof, sent to the print command.
fn print(p: &FontProject, text: &str, master: &str, command: &[String]) -> Result<Done, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let (head, words) = text.split_once('|').unwrap_or((text, ""));
    let (head, master) = master_of(p, head, master)?;
    let first = head.split_whitespace().next().unwrap_or("").to_string();
    let size = first.parse::<f32>().ok();
    let options = if size.is_some() { head[first.len()..].to_string() } else { head };
    let file = std::env::temp_dir().join(format!("glyphforge-proof-{}-{}.pdf", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let done = (|| {
        let (said, _) = crate::pdf::save(p, &master, words.trim(), &file.to_string_lossy(), size.unwrap_or(36.0), &options)?;
        let answer = send(command, &file)?;
        // The note of the proof follows its page count.
        let (pages, note) = said.split_once(" with ").map_or(("", said.as_str()), |(_, rest)| rest.split_once("; ").unwrap_or((rest, "")));
        let mut notes = vec![format!("Sent {} of {} to `{}`", pages, master, command.join(" "))];
        notes.extend([note.to_string(), answer].into_iter().filter(|s| !s.is_empty()));
        Ok(Done { files: Vec::new(), notes })
    })();
    let _ = std::fs::remove_file(&file);
    done
}

/// Run the command with the file as its last word; give what it said.
fn send(command: &[String], file: &Path) -> Result<String, String> {
    let (program, args) = command.split_first().ok_or("cannot print: no command")?;
    let fail = |e: std::io::Error| format!("cannot print with `{}`: {}", program, e);
    // Into files, not pipes: a command that leaves a helper behind would hold a pipe open.
    let (out, err) = (file.with_extension("out"), file.with_extension("err"));
    // New files only: the temporary folder is shared.
    let make = |p: &Path| std::fs::File::options().write(true).create_new(true).open(p).map_err(fail);
    let answer = (|| {
    let mut child = Command::new(program).args(args).arg(file).stdin(Stdio::null()).stdout(make(&out)?).stderr(make(&err)?).spawn().map_err(fail)?;
    let start = std::time::Instant::now();
    while child.try_wait().map_err(fail)?.is_none() {
        if start.elapsed().as_secs() >= 60 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("cannot print: `{}` did not finish within a minute", program));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let status = child.wait().map_err(fail)?;
    let text = |p: &Path| {
        let mut b = Vec::new();
        let _ = std::fs::File::open(p).and_then(|f| f.take(1200).read_to_end(&mut b));
        String::from_utf8_lossy(&b).trim().chars().take(300).collect::<String>()
    };
    if !status.success() {
        return Err(format!("cannot print: `{}` failed ({}) {}", program, status, text(&err)));
    }
    Ok(text(&out))
    })();
    let _ = (std::fs::remove_file(&out), std::fs::remove_file(&err));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gf-outputs-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn test_fonts_are_installed_and_removed_and_others_are_left_alone() {
        let p = crate::opentype::seed_demo_project();
        let fonts = folder("fonts");
        std::fs::write(fonts.join("Mine.ttf"), b"mine").unwrap();
        let one = install(&p, "", "Regular", &fonts).unwrap();
        assert_eq!(one.files.len(), 1, "{:?}", one);
        assert!(std::fs::read(&one.files[0].0).unwrap().starts_with(&[0, 1, 0, 0]));
        let all = install(&p, "all", "Regular", &fonts).unwrap();
        assert!(all.files.len() > 1);
        // A file of someone else in our folder is not replaced.
        let name = one.files[0].0.clone();
        std::fs::write(fonts.join(OURS).join(LIST), "../Mine.ttf\n").unwrap();
        assert!(install(&p, "", "Regular", &fonts).unwrap_err().contains("not put there"));
        std::fs::write(fonts.join(OURS).join(LIST), format!("../Mine.ttf\n{}\n", name.file_name().unwrap().to_string_lossy())).unwrap();
        let gone = uninstall(&fonts).unwrap();
        assert!(!name.exists() && fonts.join("Mine.ttf").exists(), "{:?}", gone);
        assert!(!std::fs::read_dir(fonts.join(OURS)).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with('.')));
        assert!(install(&p, "both", "Regular", &fonts).is_err() && install(&p, "in=Nope", "Regular", &fonts).is_err());
        // A name that the list could not hold is refused, not left behind.
        let mut hidden = p.clone();
        hidden.family_name = ".Hidden".into();
        assert!(install(&hidden, "", "Regular", &fonts).unwrap_err().contains("usable file name"));
        assert!(!fonts.join(OURS).join(".Hidden-Regular.ttf").exists());
        std::fs::remove_dir_all(&fonts).unwrap();
        assert!(uninstall(&fonts).unwrap().notes[0].contains("No test fonts"));
    }

    #[cfg(unix)]
    #[test]
    fn a_proof_goes_to_the_print_command() {
        let p = crate::opentype::seed_demo_project();
        let dir = folder("print");
        let kept = dir.join("got.pdf");
        // A stand-in for the printer: it keeps the file it was given.
        let script = dir.join("printer.sh");
        std::fs::write(&script, format!("cp \"$1\" '{}'\necho taken\n", kept.display())).unwrap();
        let command = ["sh".to_string(), script.to_string_lossy().to_string()];
        let done = print(&p, "48 page=a5 | AAA", "Regular", &command).unwrap();
        assert!(done.line().starts_with("Sent 1 page of Regular") && done.line().contains("taken"), "{}", done.line());
        assert!(std::fs::read(&kept).unwrap().starts_with(b"%PDF"));
        // A helper left running by the command is not waited for.
        std::fs::write(&script, "sleep 20 &\necho taken\n").unwrap();
        let start = std::time::Instant::now();
        assert!(print(&p, "| A", "Regular", &command).unwrap().line().contains("taken"));
        assert!(start.elapsed().as_secs() < 10);
        assert!(print(&p, "| A", "Regular", &["false".into()]).unwrap_err().contains("failed"));
        assert!(print(&p, "| A", "Regular", &["gf-no-such-printer".into()]).unwrap_err().contains("cannot print"));
        std::fs::remove_dir_all(&dir).unwrap();
        // Without a command of its own, a test never prints.
        if std::env::var_os("GLYPHFORGE_PRINT_COMMAND").is_none() {
            assert!(crate::actions::run(&mut p.clone(), "print_proof", "", &[]).unwrap_err().contains("cannot print"));
        }
    }
}
