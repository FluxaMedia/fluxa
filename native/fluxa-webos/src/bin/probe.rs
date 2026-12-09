use fluxa_webos::diagnostics::Report;

fn main() {
    let report = Report::collect();
    for (key, value) in &report.tags {
        println!("{key} = {value}");
    }
    for (key, value) in &report.extras {
        println!("--- {key}\n{value}");
    }
}
