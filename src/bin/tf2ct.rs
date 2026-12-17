//! Console diagnostics binary for the TF2 Chat Translator.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = tf2_chat_translator::selftest::cli_main(&args);
    std::process::exit(code);
}
