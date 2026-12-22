//! `androi-ipa file.ipa root`: Import IPA without the app around it, for CI's UI test.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = std::fs::File::open(&a[1]).expect("the IPA");
    match androi::ipa::unpack(&f, a[2].as_ref(), &mut |_| {}) {
        Ok((id, name)) => println!("{id} {name}"),
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}
