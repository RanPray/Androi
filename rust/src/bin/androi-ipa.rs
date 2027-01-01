//! `androi-ipa file.ipa root`: Import IPA without the app around it, for CI's UI test; `androi-ipa sileo folder root
//! androk`: the same for Sileo, whose parts are downloaded into the folder.
fn fetch(url: &str, to: &std::path::Path) -> std::io::Result<()> {
    let s = std::process::Command::new("curl").args(["-fsSL", "--retry", "3", "-m", "600", "-o"]).arg(to).arg(url).status()?;
    if s.success() { Ok(()) } else { Err(std::io::Error::other(format!("{url}: curl ended with {s}"))) }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "sileo" {
        return androi::sileo::get(a[2].as_ref(), &androi::sileo::PARTS, fetch).and_then(|()| androi::sileo::set_up(a[3].as_ref(), a[2].as_ref(), a[4].as_ref())).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    }
    if a[1] == "wallpaper" { // file, root: into iOS 18, and the statements for PosterBoard's database, which the app runs through Android
        let end = androi::tendies::install(&std::fs::File::open(&a[2]).expect("the wallpaper"), a[3].as_ref());
        return println!("{}", end.expect("a good wallpaper").1.join("\n"));
    }
    if a[1] == "serve" { return androi::ipa::serve(a[2].as_ref(), "18.7.2", || true); } // root: Androi's side of Androi Store
    let f = std::fs::File::open(&a[1]).expect("the IPA");
    let root = a[2].as_ref();
    match androi::ipa::unpack(&f, root, &androi::ios::version(root), &mut |_| {}) {
        Ok((id, name)) => println!("{id} {name}"),
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}
