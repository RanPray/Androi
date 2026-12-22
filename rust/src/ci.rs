//! What CI's UI test (tools/ui_test.py) needs besides androk:
//! `androi-ci apps image.dmg dir` extracts what draws the UI and the lite root leaves out (main.rs, HEAVY);
//! `androi-ci ready root` prepares a root the way the app does before every boot.

const UI: [&str; 5] = ["Applications", "System/Library/AccessibilityBundles", "System/Library/PreferenceBundles",
    "System/Library/ExtensionKit", "System/Library/OnBoardingBundles"];

/// Whether path lies outside UI and does not lead to it.
fn skip(path: &str) -> bool {
    let within = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    !UI.iter().any(|u| within(path, u) || within(u, path))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["apps", image, dir] => androi::prep::open_image(image.as_ref()).and_then(|mut i| i.extract(dir.as_ref(), &skip, &mut |_, _| {})).map_err(|e| e.to_string()),
        ["ready", root] => androi::ios::ready(root.as_ref()),
        _ => Err("usage: androi-ci apps image.dmg dir | ready root".into()),
    };
    if let Err(e) = r { eprintln!("{e}"); std::process::exit(1); }
}

#[test]
fn only_the_ui_is_kept() {
    assert!(!skip("System") && !skip("System/Library") && !skip("Applications/Preferences.app") && !skip("System/Library/ExtensionKit"));
    assert!(skip("usr") && skip("System/Library/Health") && skip("System/Library/ExtensionKitX") && skip("ApplicationsX"));
}
