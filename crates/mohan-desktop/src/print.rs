//! Printing wristbands, token slips, sample labels and receipts (features modelled on the OpenMRS printer
//! module). The page is built as small HTML and printed: in the browser through a hidden frame, on the
//! desktop by opening it in the system browser, which shows the print dialog.
use crate::api::{J, fmt_time};
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::Value;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A simple Code-39 style barcode drawn as bars (readable by most scanners for A–Z, 0–9 and '-').
fn barcode(text: &str) -> String {
    const CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%*";
    const PATTERNS: [&str; 44] = [
        "nnnwwnwnn", "wnnwnnnnw", "nnwwnnnnw", "wnwwnnnnn", "nnnwwnnnw", "wnnwwnnnn", "nnwwwnnnn", "nnnwnnwnw", "wnnwnnwnn", "nnwwnnwnn",
        "wnnnnwnnw", "nnwnnwnnw", "wnwnnwnnn", "nnnnwwnnw", "wnnnwwnnn", "nnwnwwnnn", "nnnnnwwnw", "wnnnnwwnn", "nnwnnwwnn", "nnnnwwwnn",
        "wnnnnnnww", "nnwnnnnww", "wnwnnnnwn", "nnnnwnnww", "wnnnwnnwn", "nnwnwnnwn", "nnnnnnwww", "wnnnnnwwn", "nnwnnnwwn", "nnnnwnwwn",
        "wwnnnnnnw", "nwwnnnnnw", "wwwnnnnnn", "nwnnwnnnw", "wwnnwnnnn", "nwwnwnnnn", "nwnnnnwnw", "wwnnnnwnn", "nwwnnnwnn", "nwnwnwnnn",
        "nwnwnnnwn", "nwnnnwnwn", "nnnwnwnwn", "nwnnwnwnn",
    ];
    let mut x = 0.0;
    let mut bars = String::new();
    let data = format!("*{}*", text.to_uppercase());
    for ch in data.chars() {
        let Some(i) = CHARS.find(ch) else { continue };
        for (k, w) in PATTERNS[i].chars().enumerate() {
            let width = if w == 'w' { 3.0 } else { 1.0 };
            if k % 2 == 0 {
                bars.push_str(&format!("<rect x='{x}' y='0' width='{width}' height='40'/>"));
            }
            x += width;
        }
        x += 1.0;
    }
    format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {x} 40' height='40' preserveAspectRatio='none' style='width:100%;max-width:{}px'>{bars}</svg>", x * 1.4)
}

fn page(title: &str, size: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{}</title><style>@page {{ size: {size}; margin: 4mm; }}
         body {{ font-family: -apple-system, 'Segoe UI', Arial, sans-serif; margin: 0; color: #000; }} .big {{ font-size: 18px; font-weight: 700; }}
         .muted {{ color: #444; font-size: 11px; }} table {{ border-collapse: collapse; width: 100%; font-size: 12px; }} td, th {{ border-bottom: 1px solid #ccc; padding: 3px 4px; text-align: left; }}
         .r {{ text-align: right; }} .box {{ border: 1px solid #000; padding: 6px 8px; border-radius: 6px; }}</style></head>
         <body onload='setTimeout(function(){{window.print()}},150)'>{body}</body></html>",
        esc(title)
    )
}

/// The printable HTML for a kind of slip.
pub fn render(kind: &str, d: &Value) -> String {
    match kind {
        "wristband" => {
            let age = d.num("ageYears").map(|a| format!("{}{a} y", if d.flag("ageIsEstimate") { "~" } else { "" })).unwrap_or_default();
            let name = d.ostr("givenName").map(|g| format!("{g} {}", d.str_("familyName"))).unwrap_or_else(|| d.str_("alias"));
            page("Wristband", "250mm 30mm", &format!(
                "<div class='box' style='display:flex;gap:12px;align-items:center'><div><div class='big'>{}</div><div>UHID {} · {} · {}</div>
                 <div class='muted'>{}</div></div><div style='flex:1'>{}</div></div>",
                esc(name.trim()), esc(&d.str_("uhid")), esc(&d.str_("sex")), esc(&age),
                if d.flag("provisional") { "PROVISIONAL ID" } else { "" }, barcode(&d.str_("uhid"))))
        }
        "token" => page("Token", "80mm 60mm", &format!(
            "<div style='text-align:center'><div class='muted'>{}</div><div style='font-size:46px;font-weight:800'>{}</div><div>{}</div>
             <div class='muted'>{}</div></div>",
            esc(&d.str_("unitName")), esc(&d.str_("token")), esc(&d.str_("label")), esc(&fmt_time(d.ostr("at").as_deref())))),
        "sample" => page("Sample label", "50mm 25mm", &format!(
            "<div style='font-size:11px'><b>{}</b> · {}<br>{} · {}</div>{}<div style='font-size:10px'>{}</div>",
            esc(&d.str_("patientLabel")), esc(&d.str_("uhid")), esc(&d.str_("name")), esc(&d.str_("specimen")), barcode(&d.str_("sampleNo")), esc(&d.str_("sampleNo")))),
        "bill" => {
            let b = &d["bill"];
            let rows: String = d.arr("lines").iter().filter(|l| l["removedAt"].is_null()).map(|l| format!(
                "<tr><td>{}</td><td class='r'>{}</td><td class='r'>{}</td><td class='r'>{}</td></tr>",
                esc(&l.str_("description")), l.num("qty").unwrap_or(1.0), rupees(l.int("unitPaise")),
                rupees(l.int("amount") - l.int("discountPaise")))).collect();
            let pays: String = d.arr("payments").iter().map(|y| format!(
                "<tr><td>{} · {}</td><td colspan='2'>{}</td><td class='r'>{}</td></tr>",
                esc(&y.str_("receiptNo")), esc(&y.str_("mode")), esc(&fmt_time(y.ostr("takenAt").as_deref())), rupees(y.int("amountPaise")))).collect();
            page("Bill", "A5", &format!(
                "<div class='big'>Bill {}</div><div>{} · UHID {} · payer {}</div><table><tr><th>Item</th><th class='r'>Qty</th><th class='r'>Rate</th><th class='r'>Amount</th></tr>{rows}
                 <tr><th colspan='3' class='r'>Total (after discounts)</th><th class='r'>{}</th></tr>{pays}
                 <tr><th colspan='3' class='r'>Balance</th><th class='r'>{}</th></tr></table><p class='muted'>SYNTHETIC TEST DATA — not a tax invoice</p>",
                esc(&b.str_("billNo")), esc(&b.str_("patientLabel")), esc(&b.str_("uhid")), esc(&b.str_("payer")), rupees(b.int("net")), rupees(b.int("balance"))))
        }
        "payslip" => {
            let rows = |kind: &str| -> String {
                d.arr("lines").iter().filter(|l| l.str_("kind") == kind).map(|l| format!("<tr><td>{}</td><td class='r'>{}</td></tr>", esc(&l.str_("name")), rupees(l.int("amount")))).collect()
            };
            let notes: String = d.arr("notes").iter().filter_map(|n| n.as_str().map(|t| format!("<div class='muted'>{}</div>", esc(t)))).collect();
            page("Payslip", "A5", &format!(
                "<div class='big'>Payslip · {}</div><div>{} · {} · {}</div><div class='muted'>Paid for {} of {} days · {}</div>
                 <table><tr><th>Earnings</th><th class='r'>Amount</th></tr>{}<tr><th>Gross</th><th class='r'>{}</th></tr></table>
                 <table style='margin-top:8px'><tr><th>Deductions</th><th class='r'>Amount</th></tr>{}<tr><th>Total deductions</th><th class='r'>{}</th></tr></table>
                 <p class='big'>Net pay {}</p>{notes}<p class='muted'>SYNTHETIC TEST DATA</p>",
                esc(&d.str_("month")), esc(&d.str_("name")), esc(&d.str_("employeeNo")), esc(&d.str_("designation")),
                d.num("paidDays").unwrap_or(0.0), d.num("monthDays").unwrap_or(0.0), esc(&d.str_("payMode")),
                rows("earning"), rupees(d.int("gross")), rows("deduction"), rupees(d.int("deductions")), rupees(d.int("net"))))
        }
        _ => page("Print", "A5", &format!("<pre>{}</pre>", esc(&d.to_string()))),
    }
}

/// Print an HTML page.
pub fn print_html(html: String) {
    #[cfg(target_arch = "wasm32")]
    {
        let js = format!(
            "const f=document.createElement('iframe');f.style.cssText='position:fixed;width:0;height:0;border:0';document.body.appendChild(f);
             f.contentDocument.open();f.contentDocument.write({});f.contentDocument.close();setTimeout(()=>f.remove(),60000);",
            serde_json::to_string(&html).unwrap_or_default()
        );
        document::eval(&js);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = std::env::temp_dir().join(format!("mohan-print-{}.html", uuid::Uuid::new_v4()));
        if std::fs::write(&path, html).is_ok() {
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&path).spawn();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(&path).spawn();
            #[cfg(all(unix, not(target_os = "macos")))]
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        }
    }
}

#[component]
pub fn PrintButton(kind: String, data: Value, #[props(default)] label: Option<String>) -> Element {
    let text = label.unwrap_or_else(|| "Print".into());
    rsx! {
        button { class: "btn btn-sm", title: format!("Print {kind}"), onclick: move |e| { e.stop_propagation(); print_html(render(&kind, &data)); }, "🖨 {text}" }
    }
}
