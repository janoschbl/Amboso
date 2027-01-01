//! Asks what the phone app asks, against a real server. Usage: ask <server> <token> [name args]...
//! Prints how long each answer took and how it starts.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = std::env::temp_dir().join(format!("amboso-ask-{}", std::process::id()));
    amboso_mobile::keep_in(&folder);
    let login = serde_json::json!({ "address": args[0], "token": args[1] }).to_string();
    let mut failed = false;
    let mut ask = |name: &str, args: &str| {
        let start = std::time::Instant::now();
        let answer = amboso_mobile::call(name, args);
        failed |= answer.starts_with("{\"error");
        let short: String = answer.chars().take(300).collect();
        println!("{name} {args}: {:?}, {} bytes\n  {short}\n", start.elapsed(), answer.len());
    };
    let start = std::time::Instant::now();
    let answer = amboso_mobile::call("use_token", &login);
    assert!(answer.starts_with("{\"ok"), "{answer}");
    println!("use_token: {:?}\n", start.elapsed());
    for pair in args[2..].chunks(2) {
        ask(&pair[0], &pair[1]);
    }
    let _ = std::fs::remove_dir_all(folder);
    std::process::exit(i32::from(failed));
}
