//! The environment tersh passes to the programs it starts.
//!
//! The Linux AppImage's launcher points `PATH`, `LD_LIBRARY_PATH`,
//! `PYTHONHOME`, `XDG_DATA_DIRS`, `GTK_*` and more into the bundle so the app
//! finds its own libraries. A shell must not inherit that: system programs
//! would load the bundle's libraries (`grep: ...libpcre2-8.so.0: no version
//! information`, `symbol lookup error`). [`without_bundle`] undoes it.

/// Variables to remove and to set so a child gets the user's environment back.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EnvCleanup {
    pub remove: Vec<String>,
    pub set: Vec<(String, String)>,
}

/// Set by the AppImage runtime, its launcher or tersh's wrapper; meaningless to children.
const BUNDLE_ONLY: [&str; 7] =
    ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "APPIMAGE_GTK_THEME", "APPIMAGE_EXTRACT_AND_RUN", "TERSH_WRAPPER"];

/// Changes that strip the bundle from `vars` (the current environment).
///
/// Bundle paths are under `$APPDIR`, under any AppImage mount of tersh
/// (`/tmp/.mount_tersh*`, left over when one tersh restarted into another),
/// or under the installer's extracted copy (`~/.local/share/tersh/app`).
/// Path lists keep their other entries; a variable left empty is removed.
pub fn without_bundle(vars: &[(String, String)]) -> EnvCleanup {
    let get = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let mut roots: Vec<String> = Vec::new();
    if let Some(appdir) = get("APPDIR").filter(|d| !d.is_empty()) {
        roots.push(appdir.trim_end_matches('/').to_string());
    }
    let data_home = get("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .or_else(|| get("HOME").map(|home| format!("{home}/.local/share")));
    if let Some(data_home) = data_home {
        roots.push(format!("{}/tersh/app", data_home.trim_end_matches('/')));
    }
    let in_bundle = |entry: &str| {
        entry.contains("/.mount_tersh")
            || roots.iter().any(|root| entry.strip_prefix(root.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    };

    let mut cleanup = EnvCleanup::default();
    let wrapper_theme = get("APPIMAGE_GTK_THEME");
    for (key, value) in vars {
        if BUNDLE_ONLY.contains(&key.as_str()) || (key == "GTK_THEME" && Some(value.as_str()) == wrapper_theme) {
            cleanup.remove.push(key.clone());
            continue;
        }
        let entries: Vec<&str> = value.split(':').collect();
        if !entries.iter().any(|e| in_bundle(e)) {
            continue;
        }
        let kept: Vec<&str> = entries.into_iter().filter(|e| !e.is_empty() && !in_bundle(e)).collect();
        if kept.is_empty() {
            cleanup.remove.push(key.clone());
        } else {
            cleanup.set.push((key.clone(), kept.join(":")));
        }
    }
    cleanup
}

/// Standard comprehensive `LS_COLORS` mapping covering directory kinds, permissions,
/// device nodes, archives, media, documents, source code, and temporary files.
pub const DEFAULT_LS_COLORS: &str = "rs=0:di=01;34:ln=01;36:mh=00:pi=40;33:so=01;35:do=01;35:bd=40;33;01:cd=40;33;01:or=40;31;01:mi=00:su=37;41:sg=30;43:ca=00:tw=30;42:ow=34;42:st=37;44:ex=01;32:*.7z=01;31:*.ace=01;31:*.alz=01;31:*.apk=01;31:*.arc=01;31:*.arj=01;31:*.bz=01;31:*.bz2=01;31:*.cab=01;31:*.cpio=01;31:*.crate=01;31:*.deb=01;31:*.drpm=01;31:*.dwm=01;31:*.dz=01;31:*.ear=01;31:*.egg=01;31:*.esd=01;31:*.gz=01;31:*.jar=01;31:*.lha=01;31:*.lrz=01;31:*.lz=01;31:*.lz4=01;31:*.lzh=01;31:*.lzma=01;31:*.lzo=01;31:*.pyz=01;31:*.rar=01;31:*.rpm=01;31:*.rz=01;31:*.sar=01;31:*.swm=01;31:*.t7z=01;31:*.tar=01;31:*.taz=01;31:*.tbz=01;31:*.tbz2=01;31:*.tgz=01;31:*.tlz=01;31:*.txz=01;31:*.tz=01;31:*.tzo=01;31:*.tzst=01;31:*.udeb=01;31:*.war=01;31:*.whl=01;31:*.wim=01;31:*.xz=01;31:*.z=01;31:*.zip=01;31:*.zoo=01;31:*.zst=01;31:*.avif=01;35:*.jpg=01;35:*.jpeg=01;35:*.jxl=01;35:*.mjpg=01;35:*.mjpeg=01;35:*.gif=01;35:*.bmp=01;35:*.pbm=01;35:*.pgm=01;35:*.ppm=01;35:*.tga=01;35:*.xbm=01;35:*.xpm=01;35:*.tif=01;35:*.tiff=01;35:*.png=01;35:*.svg=01;35:*.svgz=01;35:*.mng=01;35:*.pcx=01;35:*.mov=01;35:*.mpg=01;35:*.mpeg=01;35:*.m2v=01;35:*.mkv=01;35:*.webm=01;35:*.webp=01;35:*.ogm=01;35:*.mp4=01;35:*.m4v=01;35:*.mp4v=01;35:*.vob=01;35:*.qt=01;35:*.nuv=01;35:*.wmv=01;35:*.asf=01;35:*.rm=01;35:*.rmvb=01;35:*.flc=01;35:*.avi=01;35:*.fli=01;35:*.flv=01;35:*.gl=01;35:*.dl=01;35:*.xcf=01;35:*.xwd=01;35:*.yuv=01;35:*.cgm=01;35:*.emf=01;35:*.ogv=01;35:*.ogx=01;35:*.aac=00;36:*.au=00;36:*.flac=00;36:*.m4a=00;36:*.mid=00;36:*.midi=00;36:*.mka=00;36:*.mp3=00;36:*.mpc=00;36:*.ogg=00;36:*.ra=00;36:*.wav=00;36:*.oga=00;36:*.opus=00;36:*.spx=00;36:*.xspf=00;36:*~=00;90:*#=00;90:*.bak=00;90:*.crdownload=00;90:*.dpkg-dist=00;90:*.dpkg-new=00;90:*.dpkg-old=00;90:*.dpkg-tmp=00;90:*.old=00;90:*.orig=00;90:*.part=00;90:*.rej=00;90:*.rpmnew=00;90:*.rpmorig=00;90:*.rpmsave=00;90:*.swp=00;90:*.tmp=00;90:*.ucf-dist=00;90:*.ucf-new=00;90:*.ucf-old=00;90:";

/// Default environment variables that enable rich ANSI, 256-color, Truecolor,
/// and highlighted pager/man/compiler output across the Unix tool ecosystem.
pub const COLOR_ENV_DEFAULTS: &[(&str, &str)] = &[
    ("CLICOLOR", "1"),
    ("COLOR", "1"),
    ("LS_COLORS", DEFAULT_LS_COLORS),
    ("LESS", "-R"),
    ("LESS_TERMCAP_mb", "\x1b[1;31m"),
    ("LESS_TERMCAP_md", "\x1b[1;36m"),
    ("LESS_TERMCAP_me", "\x1b[0m"),
    ("LESS_TERMCAP_so", "\x1b[01;44;33m"),
    ("LESS_TERMCAP_se", "\x1b[0m"),
    ("LESS_TERMCAP_us", "\x1b[1;32m"),
    ("LESS_TERMCAP_ue", "\x1b[0m"),
    ("GCC_COLORS", "error=01;31:warning=01;35:note=01;36:caret=01;32:locus=01:quote=01"),
    ("GREP_COLORS", "ms=01;31:mc=01;31:sl=:cx=:fn=35:ln=32:bn=32:se=36"),
    ("SYSTEMD_COLORS", "1"),
];

/// Yields `COLOR_ENV_DEFAULTS` entries for variables not already defined
/// in `inherited` or `configured`.
pub fn with_color_defaults<'a>(
    inherited: &'a [(String, String)],
    configured: &'a [(String, String)],
) -> impl Iterator<Item = (&'static str, &'static str)> + 'a {
    COLOR_ENV_DEFAULTS.iter().copied().filter(move |(key, _)| {
        !inherited.iter().any(|(k, _)| k == key) && !configured.iter().any(|(k, _)| k == key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn leaves_a_normal_environment_alone() {
        let env = vars(&[("HOME", "/home/u"), ("PATH", "/usr/bin:/bin"), ("GTK_THEME", "Adwaita")]);
        assert_eq!(without_bundle(&env), EnvCleanup::default());
    }

    #[test]
    fn strips_the_appimage_launcher() {
        let app = "/home/u/.local/share/tersh/app";
        let env = vars(&[
            ("HOME", "/home/u"),
            ("APPDIR", app),
            ("PATH", &format!("{app}/usr/bin/:{app}/usr/sbin/:/usr/local/bin:/usr/bin")),
            ("LD_LIBRARY_PATH", &format!("{app}/usr/lib/:{app}/usr/lib/x86_64-linux-gnu/")),
            ("PYTHONPATH", &format!("{app}/usr/share/pyshared/:")),
            ("GTK_EXE_PREFIX", &format!("{app}//usr")),
            ("XDG_DATA_DIRS", &format!("{app}/usr/share/:/usr/share:/var/lib/flatpak/exports/share")),
            ("GTK_THEME", "tersh"),
            ("APPIMAGE_GTK_THEME", "tersh"),
            ("TERSH_WRAPPER", "/home/u/.local/bin/tersh"),
            ("EDITOR", "nvim"),
        ]);
        let cleanup = without_bundle(&env);
        let mut removed = cleanup.remove.clone();
        removed.sort();
        assert_eq!(
            removed,
            ["APPDIR", "APPIMAGE_GTK_THEME", "GTK_EXE_PREFIX", "GTK_THEME", "LD_LIBRARY_PATH", "PYTHONPATH", "TERSH_WRAPPER"]
        );
        assert_eq!(
            cleanup.set,
            vars(&[("PATH", "/usr/local/bin:/usr/bin"), ("XDG_DATA_DIRS", "/usr/share:/var/lib/flatpak/exports/share")])
        );
    }

    #[test]
    fn strips_stale_mounts_from_an_earlier_tersh() {
        let env = vars(&[
            ("HOME", "/home/u"),
            ("APPDIR", "/tmp/.mount_tershAbC123"),
            ("PATH", "/tmp/.mount_tershAbC123/usr/bin:/home/u/.local/share/tersh/app/usr/bin:/tmp/.mount_tershXyZ/usr/bin:/usr/bin"),
        ]);
        assert_eq!(without_bundle(&env).set, vars(&[("PATH", "/usr/bin")]));
    }

    #[test]
    fn keeps_lookalike_paths() {
        let env = vars(&[("HOME", "/home/u"), ("PATH", "/home/u/.local/share/tersh/apps/bin:/usr/bin")]);
        assert_eq!(without_bundle(&env), EnvCleanup::default());
    }

    #[test]
    fn color_defaults_injected_when_missing_and_preserved_when_present() {
        let inherited = vars(&[("LS_COLORS", "di=32:ln=35"), ("HOME", "/home/u")]);
        let configured = vars(&[("LESS", "-FRX")]);
        let defaults: Vec<_> = with_color_defaults(&inherited, &configured).collect();

        // LS_COLORS is in inherited -> not yielded.
        assert!(!defaults.iter().any(|&(k, _)| k == "LS_COLORS"));
        // LESS is in configured -> not yielded.
        assert!(!defaults.iter().any(|&(k, _)| k == "LESS"));
        // CLICOLOR is missing from both -> yielded with "1".
        assert!(defaults.iter().any(|&(k, v)| k == "CLICOLOR" && v == "1"));
        // Pager termcaps and compiler diagnostics are yielded.
        assert!(defaults.iter().any(|&(k, _)| k == "LESS_TERMCAP_md"));
        assert!(defaults.iter().any(|&(k, _)| k == "GCC_COLORS"));
    }
}
