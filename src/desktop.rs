use crate::{APP_ID, ui::BLUE_LOGO_SVG};
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::PathBuf};

pub fn install_launcher() -> Result<()> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("could not find the user desktop data directory")?;
    let executable = env::current_exe().context("could not locate the Wireglass executable")?;
    let path = executable
        .to_str()
        .context("the executable path must be UTF-8")?;
    ensure!(
        !path.contains(['\n', '\r']),
        "the executable path contains a line break"
    );
    // Escape an Exec argument, then escape those backslashes for the desktop entry value.
    let command = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%")
        .replace('\\', "\\\\");

    let icons = data.join("icons/hicolor/scalable/apps");
    let applications = data.join("applications");
    fs::create_dir_all(&icons)?;
    fs::create_dir_all(&applications)?;
    fs::write(icons.join(format!("{APP_ID}.svg")), BLUE_LOGO_SVG)?;
    let launcher = applications.join(format!("{APP_ID}.desktop"));
    fs::write(
        &launcher,
        format!(
            "[Desktop Entry]\nType=Application\nName=Wireglass\n\
             Comment=Mirror and control an iPhone or iPad over USB\n\
             Exec=\"{command}\"\nIcon={APP_ID}\nStartupWMClass={APP_ID}\nCategories=Utility;\n"
        ),
    )?;
    println!("Installed Wireglass launcher at {}", launcher.display());
    Ok(())
}
