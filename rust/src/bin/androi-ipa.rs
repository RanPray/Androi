//! `androi-ipa file.ipa root`: Import IPA without the app around it, for CI's UI test; `androi-ipa sileo folder root
//! androk`: the same for Sileo, from a folder with its two files.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "sileo" {
        return androi::sileo::set_up(a[3].as_ref(), a[2].as_ref(), a[4].as_ref()).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    }
    let f = std::fs::File::open(&a[1]).expect("the IPA");
    match androi::ipa::unpack(&f, a[2].as_ref(), &mut |_| {}) {
        Ok((id, name)) => println!("{id} {name}"),
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}
