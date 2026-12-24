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

fn lines(s: &str) -> String {
    esc(s.trim()).replace('\n', "<br>")
}

/// "2026-12-24" → "24 Dec 2026".
pub fn fmt_day(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso.get(..10).unwrap_or(iso), "%Y-%m-%d").map(|d| d.format("%d %b %Y").to_string()).unwrap_or_else(|_| iso.to_string())
}

fn trim_num(x: f64) -> String {
    if x.fract().abs() < 1e-9 { format!("{}", x as i64) } else { format!("{x}") }
}

/// The hospital's logo, only if it is a plain picture (never markup).
fn safe_logo(h: &Value) -> Option<String> {
    let l = h.ostr("logo")?;
    let ok = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/webp;base64,"].iter().any(|p| l.starts_with(p))
        && l.split_once(',').is_some_and(|(_, d)| !d.is_empty() && d.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'='));
    ok.then_some(l)
}

/// "34 y", "~60 y" for an estimate, "8 months" for a baby.
pub fn age_text(p: &Value) -> String {
    match (p.num("age"), p.num("ageMonths")) {
        (Some(a), Some(m)) if a < 2.0 => if m < 1.0 { "under 1 month".into() } else { format!("{} months", m as i64) },
        (Some(a), _) => format!("{}{} y", if p.flag("ageIsEstimate") { "~" } else { "" }, trim_num(a.floor())),
        _ => "—".into(),
    }
}

fn sex_text(s: &str) -> &'static str {
    match s {
        "male" => "Male",
        "female" => "Female",
        "other" => "Other",
        _ => "—",
    }
}

/// The top of every full page: the hospital at the left (logo, name, address, phone), `right` at the right.
fn letterhead(h: &Value, right: &str) -> String {
    let logo = safe_logo(h).map(|l| format!("<img src=\"{l}\" alt=\"\">")).unwrap_or_default();
    let line = |v: Option<String>, pre: &str| v.filter(|x| !x.trim().is_empty()).map(|x| format!("<div>{pre}{}</div>", lines(&x))).unwrap_or_default();
    let contact = [h.ostr("phone").map(|p| format!("Phone: {p}")), h.ostr("email"), h.ostr("website")].into_iter().flatten().filter(|x| !x.trim().is_empty()).collect::<Vec<_>>().join(" · ");
    format!(
        "<div class='head'>{logo}<div class='who'><div class='dname'>{}</div>{}{}{}{}{}</div><div class='clinic'>{right}</div></div>",
        esc(&h.str_("name")),
        line(h.ostr("tagline"), ""),
        line(h.ostr("address"), ""),
        if contact.is_empty() { String::new() } else { format!("<div>{}</div>", esc(&contact)) },
        h.ostr("timings").filter(|t| !t.trim().is_empty()).map(|t| format!("<div class='small'>{}</div>", lines(&t))).unwrap_or_default(),
        h.ostr("registrationNo").filter(|t| !t.trim().is_empty()).map(|t| format!("<div class='small'>Regn. No. {}</div>", esc(&t))).unwrap_or_default(),
    )
}

/// A full page (A4 or A5) with the hospital's letterhead; `mark` is printed across it (PREVIEW, CANCELLED).
fn sheet(title: &str, paper: &str, mark: &str, body: &str) -> String {
    let a5 = paper == "A5";
    let (w, h, m, font) = if a5 { (148, 210, [9, 10, 10, 10], 9.5) } else { (210, 297, [12, 14, 14, 14], 10.5) };
    let size = if a5 { "A5" } else { "A4" };
    format!(
        "<!doctype html><html lang='en'><head><meta charset='utf-8'><title>{title}</title><style>
@page {{ size: {size}; margin: {mt}mm {mr}mm {mb}mm {ml}mm; }}
* {{ box-sizing: border-box; }} html, body {{ margin: 0; padding: 0; }}
body {{ font-family: 'Segoe UI', 'Noto Sans', Arial, sans-serif; color: #111; font-size: {font}pt; line-height: 1.35; -webkit-print-color-adjust: exact; print-color-adjust: exact; }}
.sheet {{ min-height: {minh}mm; display: flex; flex-direction: column; position: relative; }}
.head {{ display: flex; gap: 4mm; align-items: flex-start; border-bottom: 1.6pt solid #1f4e79; padding-bottom: 2.5mm; }}
.head img {{ max-height: {logo}mm; max-width: 30mm; object-fit: contain; }}
.who {{ flex: 1; font-size: 0.9em; }} .dname {{ font-size: 1.7em; font-weight: 700; color: #1f4e79; }}
.clinic {{ text-align: right; font-size: 0.92em; max-width: 46%; }} .clinic b {{ font-size: 1.15em; }}
.pt {{ display: flex; flex-wrap: wrap; gap: 1mm 6mm; padding: 2mm 0; border-bottom: 0.6pt solid #999; }}
.pt span b, .vit span b {{ font-weight: 600; color: #444; }}
.vit {{ display: flex; flex-wrap: wrap; gap: 1mm 5mm; padding: 1.5mm 0; font-size: 0.95em; }}
.sec {{ margin-top: 2mm; }} .lbl {{ font-weight: 700; font-size: 0.85em; text-transform: uppercase; letter-spacing: 0.04em; color: #1f4e79; }}
h1 {{ font-size: 1.35em; margin: 3mm 0 1mm; text-align: center; letter-spacing: 0.03em; }}
.rx {{ font: italic 700 2em Georgia, 'Times New Roman', serif; margin: 2.5mm 0 1mm; }}
ol {{ margin: 0; padding-left: 6mm; }} li {{ margin-bottom: 2.2mm; break-inside: avoid; }}
.med {{ font-weight: 700; }} .how {{ margin-top: 0.4mm; }} .note {{ font-style: italic; color: #333; }}
table {{ border-collapse: collapse; width: 100%; margin-top: 2mm; }} td, th {{ border-bottom: 0.5pt solid #bbb; padding: 1.2mm 1.5mm; text-align: left; vertical-align: top; }}
th {{ font-size: 0.85em; text-transform: uppercase; letter-spacing: 0.03em; color: #1f4e79; border-bottom: 1pt solid #1f4e79; }} .r {{ text-align: right; }}
.total td, .total th {{ border-top: 1pt solid #111; border-bottom: 0; font-weight: 700; }}
.end {{ margin-top: auto; padding-top: 6mm; display: flex; justify-content: space-between; align-items: flex-end; gap: 6mm; break-inside: avoid; }}
.fu {{ font-size: 0.95em; flex: 1; }} .sign {{ text-align: center; min-width: 48mm; }} .sign .space {{ height: {sign}mm; }}
.sign .line {{ border-top: 0.8pt solid #111; padding-top: 1mm; font-weight: 600; }}
.small {{ font-size: 0.82em; color: #555; }} .abn {{ font-weight: 700; }}
.foot {{ margin-top: 2mm; border-top: 0.4pt solid #bbb; padding-top: 1mm; display: flex; justify-content: space-between; gap: 4mm; }}
.void {{ position: absolute; top: 35%; left: 0; right: 0; text-align: center; font-size: 3.4em; font-weight: 800; color: rgba(200,0,0,0.25); transform: rotate(-18deg); pointer-events: none; }}
@media screen {{ html {{ background: #e5e7eb; }} body {{ width: {w}mm; min-height: {h}mm; margin: 0 auto; padding: {mt}mm {mr}mm {mb}mm {ml}mm; background: #fff; }} }}
</style></head><body onload='setTimeout(function(){{window.print()}},200)'><div class='sheet'>{void}{body}</div></body></html>",
        title = esc(title),
        mt = m[0], mr = m[1], mb = m[2], ml = m[3],
        minh = h - m[0] - m[2] - 3,
        logo = if a5 { 14 } else { 18 },
        sign = if a5 { 14 } else { 18 },
        void = if mark.is_empty() { String::new() } else { format!("<div class='void'>{}</div>", esc(mark)) },
    )
}

fn section(title: &str, body: &str) -> String {
    if body.trim().is_empty() { String::new() } else { format!("<div class='sec'><div class='lbl'>{title}</div><div>{body}</div></div>") }
}

/// The line under the letterhead that says whose page this is.
fn patient_line(p: &Value, extra: &[(&str, String)]) -> String {
    let mut out = format!(
        "<span><b>Name:</b> {}</span><span><b>Age / Sex:</b> {} / {}</span><span><b>UHID:</b> {}</span>",
        esc(&p.str_("name")), esc(&age_text(p)), sex_text(&p.str_("sex")), esc(&p.str_("uhid"))
    );
    if let Some(ph) = p.ostr("phone").filter(|x| !x.trim().is_empty()) {
        out.push_str(&format!("<span><b>Phone:</b> {}</span>", esc(&ph)));
    }
    for (k, v) in extra {
        if !v.trim().is_empty() {
            out.push_str(&format!("<span><b>{k}:</b> {}</span>", esc(v)));
        }
    }
    format!("<div class='pt'>{out}</div>")
}

fn doctor_block(d: &Value) -> String {
    let opt = |k: &str| d.ostr(k).filter(|x| !x.trim().is_empty()).map(|x| format!("<div>{}</div>", esc(&x))).unwrap_or_default();
    format!(
        "<b>{}</b>{}{}<div>Reg. No. {}{}</div>",
        esc(&d.str_("name")), opt("qualification"), opt("specialty"), esc(&d.str_("registrationNo")),
        d.ostr("council").filter(|c| !c.trim().is_empty()).map(|c| format!(", {}", esc(&c))).unwrap_or_default()
    )
}

fn sign_block(d: &Value, left: &str) -> String {
    format!(
        "<div class='end'><div class='fu'>{left}</div><div class='sign'><div class='space'></div><div class='line'>{}</div><div class='small'>Reg. No. {}</div></div></div>",
        esc(&d.str_("name")), esc(&d.str_("registrationNo"))
    )
}

/// The prescription as a page (A4 or A5 as the hospital chose), signed by hand in the space at the bottom.
/// Generic names are in capitals. The hints shown on screen are never printed.
fn prescription_page(d: &Value) -> String {
    let pr = &d["printed"];
    let (h, doc, p) = (&pr["hospital"], &pr["doctor"], &pr["patient"]);
    let v = &d["vitals"];
    let mut vit: Vec<String> = vec![];
    if let (Some(s), Some(dia)) = (v.num("bpSystolic"), v.num("bpDiastolic")) {
        vit.push(format!("<span><b>BP</b> {}/{} mmHg</span>", trim_num(s), trim_num(dia)));
    }
    for (k, label, unit) in [("pulse", "Pulse", "/min"), ("tempC", "Temp", "°C"), ("spo2", "SpO₂", "%"), ("weightKg", "Weight", "kg"), ("heightCm", "Height", "cm")] {
        if let Some(x) = v.num(k) {
            vit.push(format!("<span><b>{label}</b> {} {unit}</span>", trim_num(x)));
        }
    }
    let meds: String = d
        .arr("meds")
        .iter()
        .filter_map(|m| serde_json::from_value::<mohan_core::rx::Med>(m.clone()).ok())
        .filter(|m| !m.is_blank())
        .map(|m| {
            let how = mohan_core::rx::dose_line(&m);
            format!(
                "<li><div class='med'>{}</div>{}{}</li>",
                esc(&mohan_core::rx::med_label(&m)),
                if how.is_empty() { String::new() } else { format!("<div class='how'>{}</div>", esc(&how)) },
                if m.note.is_empty() { String::new() } else { format!("<div class='note'>{}</div>", esc(&m.note)) }
            )
        })
        .collect();
    let mut dx: Vec<String> = d.ostr("diagnosis").filter(|x| !x.trim().is_empty()).map(|x| lines(&x)).into_iter().collect();
    dx.extend(d.arr("dx").iter().map(|x| format!("ICD-11: {} {}", esc(&x.str_("code")), esc(&x.str_("title")))));
    let cancelled = d.str_("status") == "cancelled";
    let mark = if cancelled { "CANCELLED" } else if d.str_("status") == "draft" { "PREVIEW" } else { "" };
    let text = |k: &str| d.ostr(k).map(|x| lines(&x)).unwrap_or_default();
    let no = d.ostr("rxNo").unwrap_or_default();
    let body = format!(
        "{}{}{}{}{}{}{}{}{}{}{}{}<div class='foot small'><span>{}{}{}</span><span>Not valid without the doctor’s signature</span></div>",
        letterhead(h, &doctor_block(doc)),
        patient_line(p, &[("Date", fmt_day(&d.str_("rxDate"))), ("℞ No.", no.clone())]),
        if vit.is_empty() { String::new() } else { format!("<div class='vit'>{}</div>", vit.join("")) },
        section("Allergies", &esc(&pr.str_("allergies"))),
        section("Complaints", &text("complaints")),
        section("Findings", &text("findings")),
        section("Diagnosis", &dx.join("<br>")),
        if meds.is_empty() { String::new() } else { format!("<div class='rx'>℞</div><ol>{meds}</ol>") },
        section("Advice", &text("advice")),
        section("Investigations", &text("tests")),
        section("Referral", &text("referral")),
        sign_block(doc, &d.ostr("followUp").filter(|x| !x.trim().is_empty()).map(|x| format!("<b>Follow-up:</b> {}", lines(&x))).unwrap_or_default()),
        if no.is_empty() { "Prescription (not issued)".to_string() } else { format!("Prescription {}", esc(&no)) },
        if cancelled { " · cancelled" } else { "" },
        h.ostr("printFooter").filter(|x| !x.trim().is_empty()).map(|x| format!(" · {}", esc(&x))).unwrap_or_default(),
    );
    sheet(&format!("Prescription {no}"), &h.str_("rxPaper"), mark, &body)
}

/// The hospital's details, fetched once after sign-in and again when they are changed.
pub static HOSPITAL: GlobalSignal<Value> = Signal::global(|| Value::Null);

pub async fn load_hospital() {
    if let Ok(h) = crate::api::get("/v1/hospital").await {
        *HOSPITAL.write() = h;
    }
}

/// The hospital that prints at the top: the one sent with the page's data, else the one this app has loaded.
fn hospital_of(d: &Value) -> Value {
    if d["hospital"].is_object() { d["hospital"].clone() } else { HOSPITAL.peek().clone() }
}

/// A demonstration copy marks its money pages so that nobody takes them for real ones.
fn demo_note(h: &Value) -> &'static str {
    if h.flag("demo") { "<p class='small'>DEMONSTRATION — made-up data, not a real bill or record</p>" } else { "" }
}

fn title_block(title: &str, rows: &[(&str, String)]) -> String {
    let rows: String = rows.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| format!("<div>{k} {}</div>", esc(v))).collect();
    format!("<b>{title}</b>{rows}")
}

fn bill_page(d: &Value) -> String {
    let (h, b) = (hospital_of(d), &d["bill"]);
    let rows: String = d
        .arr("lines")
        .iter()
        .filter(|l| l["removedAt"].is_null())
        .enumerate()
        .map(|(i, l)| {
            format!(
                "<tr><td>{}</td><td>{}</td><td class='r'>{}</td><td class='r'>{}</td><td class='r'>{}</td><td class='r'>{}</td></tr>",
                i + 1,
                esc(&l.str_("description")),
                trim_num(l.num("qty").unwrap_or(1.0)),
                rupees(l.int("unitPaise")),
                if l.int("discountPaise") > 0 { rupees(l.int("discountPaise")) } else { String::new() },
                rupees(l.int("amount") - l.int("discountPaise"))
            )
        })
        .collect();
    let pays: String = d
        .arr("payments")
        .iter()
        .map(|y| {
            format!(
                "<tr><td colspan='5'>Received · receipt {} · {} · {}</td><td class='r'>{}</td></tr>",
                esc(&y.str_("receiptNo")), esc(&y.str_("mode")), esc(&fmt_time(y.ostr("takenAt").as_deref())), rupees(y.int("amountPaise"))
            )
        })
        .collect();
    let payer = match b.str_("payer").as_str() {
        "insurance" => "Insurance".to_string(),
        "scheme" => "Government scheme".to_string(),
        "free" => "Free".to_string(),
        _ => "Self".to_string(),
    };
    // Tax: the amount before tax, then each rate (split into CGST and SGST when the hospital has a GSTIN).
    let has_gstin = h.ostr("gstin").is_some_and(|g| g.trim().len() > 8);
    let tax_rows: String = if b.int("tax") > 0 {
        let mut out = format!("<tr class='total'><td colspan='5' class='r'>Amount before tax</td><td class='r'>{}</td></tr>", rupees(b.int("gross") - b.int("discount")));
        for t in d.arr("taxLines") {
            let (pct, tax, on) = (t.num("taxPct").unwrap_or(0.0), t.int("tax"), rupees(t.int("taxable")));
            if has_gstin {
                let half = tax / 2;
                out.push_str(&format!("<tr><td colspan='5' class='r'>CGST {}% on {on}</td><td class='r'>{}</td></tr><tr><td colspan='5' class='r'>SGST {}% on {on}</td><td class='r'>{}</td></tr>",
                    trim_num(pct / 2.0), rupees(half), trim_num(pct / 2.0), rupees(tax - half)));
            } else {
                out.push_str(&format!("<tr><td colspan='5' class='r'>Tax {}% on {on}</td><td class='r'>{}</td></tr>", trim_num(pct), rupees(tax)));
            }
        }
        out
    } else {
        String::new()
    };
    let bill_title = if b.int("tax") > 0 && has_gstin { "Tax invoice" } else { "Bill" };
    let tax_ids = [h.ostr("gstin").map(|g| format!("GSTIN {g}")), h.ostr("drugLicenceNo").map(|g| format!("Drug licence {g}"))].into_iter().flatten().filter(|x| x.len() > 8).collect::<Vec<_>>().join(" · ");
    let body = format!(
        "{}{}<table><tr><th>#</th><th>Particulars</th><th class='r'>Qty</th><th class='r'>Rate</th><th class='r'>Discount</th><th class='r'>Amount</th></tr>{rows}{tax_rows}
         <tr class='total'><td colspan='5' class='r'>Total</td><td class='r'>{}</td></tr>{pays}
         <tr class='total'><td colspan='5' class='r'>{}</td><td class='r'>{}</td></tr></table>
         <div class='sec'><b>Total in words:</b> {}</div>{}
         <div class='end'><div class='fu small'>{}</div><div class='sign'><div class='space'></div><div class='line'>For {}</div><div class='small'>Authorised signatory</div></div></div>
         <div class='foot small'><span>Bill {}{}</span><span>{}</span></div>",
        letterhead(&h, &title_block(bill_title, &[("No.", b.str_("billNo")), ("Date", fmt_time(b.ostr("createdAt").as_deref()).split(',').next().unwrap_or_default().to_string()), ("Payer", format!("{payer}{}", b.ostr("payerRef").filter(|r| !r.is_empty()).map(|r| format!(" ({r})")).unwrap_or_default()))])),
        format!("<div class='pt'><span><b>Patient:</b> {}</span><span><b>UHID:</b> {}</span></div>", esc(&b.str_("patientLabel")), esc(&b.str_("uhid"))),
        rupees(b.int("net")),
        if b.int("balance") < 0 { "Refund due" } else { "Balance due" },
        rupees(b.int("balance").abs()),
        esc(&mohan_core::records::rupees_in_words(b.int("net"))),
        demo_note(&h),
        esc(&tax_ids),
        esc(&h.str_("name")),
        esc(&b.str_("billNo")),
        if b.str_("status") == "void" { " · VOID" } else { "" },
        esc(&h.str_("printFooter")),
    );
    sheet(&format!("Bill {}", b.str_("billNo")), &h.str_("rxPaper"), if b.str_("status") == "void" { "VOID" } else { "" }, &body)
}

/// One payment's receipt: `{ bill, payment }`.
fn receipt_page(d: &Value) -> String {
    let (h, b, y) = (hospital_of(d), &d["bill"], &d["payment"]);
    let refund = y.int("amountPaise") < 0;
    let body = format!(
        "{}<div class='pt'><span><b>{}:</b> {}</span><span><b>UHID:</b> {}</span></div>
         <table><tr><td>Towards</td><td>Bill {}</td></tr><tr><td>Amount</td><td><b style='font-size:1.4em'>{}</b></td></tr><tr><td>In words</td><td>{}</td></tr>
         <tr><td>Paid by</td><td>{}{}</td></tr><tr><td>Bill total</td><td>{}</td></tr><tr><td>Balance after this</td><td>{}</td></tr></table>{}
         <div class='end'><div class='fu small'>Received by {}</div><div class='sign'><div class='space'></div><div class='line'>For {}</div><div class='small'>Cashier</div></div></div>
         <div class='foot small'><span>Receipt {}</span><span>{}</span></div>",
        letterhead(&h, &title_block(if refund { "Refund" } else { "Receipt" }, &[("No.", y.str_("receiptNo")), ("Date", fmt_time(y.ostr("takenAt").as_deref()))])),
        if refund { "Paid to" } else { "Received from" },
        esc(&b.str_("patientLabel")),
        esc(&b.str_("uhid")),
        esc(&b.str_("billNo")),
        rupees(y.int("amountPaise").abs()),
        esc(&mohan_core::records::rupees_in_words(y.int("amountPaise").abs())),
        esc(&crate::api::human(&y.str_("mode"))),
        y.ostr("reference").filter(|r| !r.is_empty()).map(|r| format!(" · ref {}", esc(&r))).unwrap_or_default(),
        rupees(b.int("net")),
        rupees(b.int("balance")),
        demo_note(&h),
        esc(&y.str_("takenBy")),
        esc(&h.str_("name")),
        esc(&y.str_("receiptNo")),
        esc(&h.str_("printFooter")),
    );
    sheet(&format!("Receipt {}", y.str_("receiptNo")), "A5", "", &body)
}

/// A deposit taken from a patient, or given back: `{ receiptNo, amountPaise, mode, reference, note, takenAt, takenBy, balance, patientLabel, uhid }`.
fn deposit_page(d: &Value) -> String {
    let h = hospital_of(d);
    let back = d.int("amountPaise") < 0;
    let body = format!(
        "{}<div class='pt'><span><b>{}:</b> {}</span><span><b>UHID:</b> {}</span></div>
         <table><tr><td>Towards</td><td>{}</td></tr><tr><td>Amount</td><td><b style='font-size:1.4em'>{}</b></td></tr><tr><td>In words</td><td>{}</td></tr>
         <tr><td>Paid by</td><td>{}{}</td></tr>{}{}</table>{}
         <div class='end'><div class='fu small'>{} {}. A deposit is set against the bill; what is left is returned.</div><div class='sign'><div class='space'></div><div class='line'>For {}</div><div class='small'>Cashier</div></div></div>
         <div class='foot small'><span>Deposit {}</span><span>{}</span></div>",
        letterhead(&h, &title_block(if back { "Deposit returned" } else { "Deposit receipt" }, &[("No.", d.str_("receiptNo")), ("Date", fmt_time(d.ostr("takenAt").as_deref()))])),
        if back { "Paid to" } else { "Received from" },
        esc(&d.str_("patientLabel")),
        esc(&d.str_("uhid")),
        if back { "Deposit returned" } else { "Deposit (advance) for treatment" },
        rupees(d.int("amountPaise").abs()),
        esc(&mohan_core::records::rupees_in_words(d.int("amountPaise").abs())),
        esc(&crate::api::human(&d.str_("mode"))),
        d.ostr("reference").filter(|r| !r.is_empty()).map(|r| format!(" · ref {}", esc(&r))).unwrap_or_default(),
        d.ostr("note").filter(|r| !r.is_empty()).map(|r| format!("<tr><td>Note</td><td>{}</td></tr>", esc(&r))).unwrap_or_default(),
        if d["balance"].is_number() { format!("<tr><td>Deposit left</td><td>{}</td></tr>", rupees(d.int("balance"))) } else { String::new() },
        demo_note(&h),
        if back { "Paid by" } else { "Received by" },
        esc(&d.str_("takenBy")),
        esc(&h.str_("name")),
        esc(&d.str_("receiptNo")),
        esc(&h.str_("printFooter")),
    );
    sheet(&format!("Deposit {}", d.str_("receiptNo")), "A5", "", &body)
}

/// The discharge summary: what `GET /v1/visits/{id}/discharge-summary` returns. A draft is marked as one.
fn discharge_page(d: &Value) -> String {
    let (h, p, s, v, g) = (&d["hospital"], &d["patient"], &d["summary"], &d["visit"], &d["gathered"]);
    let outcome = d.arr("outcomes").iter().find(|o| o.str_("code") == s.str_("outcome")).map(|o| o.str_("label")).unwrap_or_default();
    let allergies: Vec<String> = g.arr("allergies").iter().filter_map(|a| a.as_str().map(String::from)).collect();
    let part = |title: &str, key: &str| section(title, &lines(&s.str_(key)));
    let is_final = s.str_("status") == "final";
    let left = v.ostr("closedAt").map(|c| fmt_time(Some(&c))).unwrap_or_default();
    let body = format!(
        "{}{}{}{}{}{}{}{}{}{}{}{}{}
         <div class='end'><div class='fu small'>{}</div><div class='sign'><div class='space'></div><div class='line'>{}</div><div class='small'>Treating doctor</div></div></div>
         <div class='foot small'><span>Discharge summary {}</span><span>{}</span></div>",
        letterhead(h, &title_block("Discharge summary", &[("No.", s.str_("number")), ("Date", fmt_time(s.ostr("finalisedAt").as_deref().or(s.ostr("writtenAt").as_deref())).split(',').next().unwrap_or_default().to_string())])),
        patient_line(p, &[
            ("Admitted", fmt_time(v.ostr("arrivedAt").as_deref())),
            (if s.str_("outcome") == "died" { "Died" } else { "Left" }, left),
            ("Ward", format!("{}{}", d.str_("unitName"), v.ostr("bed").map(|b| format!(", bed {b}")).unwrap_or_default())),
        ]),
        if allergies.is_empty() { String::new() } else { format!("<div class='sec'><b>Allergy:</b> {}</div>", esc(&allergies.join(", "))) },
        if s.str_("outcome") == "discharged" { String::new() } else { section("Outcome", &esc(&outcome)) },
        part("Diagnosis", "diagnosis"),
        part("Course in hospital", "course"),
        part("Procedures", "procedures"),
        part("Investigations", "results"),
        part(if s.str_("outcome") == "died" { "Cause and time of death" } else { "Condition on leaving" }, "conditionEnd"),
        part("Medicines to continue", "medicines"),
        part("Advice", "advice"),
        part("Follow-up", "followUp"),
        demo_note(h),
        h.ostr("phone").filter(|x| !x.trim().is_empty()).map(|x| format!("In an emergency call {}", esc(&x))).unwrap_or_default(),
        esc(&s.ostr("finalisedBy").or(g.ostr("doctor")).unwrap_or_default()),
        esc(&s.str_("number")),
        esc(&h.str_("printFooter")),
    );
    sheet(&format!("Discharge summary {}", s.str_("number")), "A4", if is_final { "" } else { "DRAFT" }, &body)
}

fn payslip_page(d: &Value) -> String {
    let h = hospital_of(d);
    let rows = |kind: &str| -> String {
        d.arr("lines").iter().filter(|l| l.str_("kind") == kind).map(|l| format!("<tr><td>{}</td><td class='r'>{}</td></tr>", esc(&l.str_("name")), rupees(l.int("amount")))).collect()
    };
    let notes: String = d.arr("notes").iter().filter_map(|n| n.as_str().map(|t| format!("<div class='small'>{}</div>", esc(t)))).collect();
    let body = format!(
        "{}<div class='pt'><span><b>Name:</b> {}</span><span><b>Employee no.:</b> {}</span><span><b>Designation:</b> {}</span><span><b>Paid days:</b> {} of {}</span><span><b>Paid by:</b> {}</span></div>
         <table><tr><th>Earnings</th><th class='r'>Amount</th></tr>{}<tr class='total'><td>Gross</td><td class='r'>{}</td></tr></table>
         <table><tr><th>Deductions</th><th class='r'>Amount</th></tr>{}<tr class='total'><td>Total deductions</td><td class='r'>{}</td></tr></table>
         <div class='sec'><b style='font-size:1.3em'>Net pay {}</b><div>{}</div></div>{notes}{}
         <div class='foot small'><span>Payslip {} · {}</span><span>Computer-made; no signature needed</span></div>",
        letterhead(&h, &title_block("Payslip", &[("Month", d.str_("month"))])),
        esc(&d.str_("name")), esc(&d.str_("employeeNo")), esc(&d.str_("designation")),
        trim_num(d.num("paidDays").unwrap_or(0.0)), trim_num(d.num("monthDays").unwrap_or(0.0)), esc(&d.str_("payMode")),
        rows("earning"), rupees(d.int("gross")), rows("deduction"), rupees(d.int("deductions")), rupees(d.int("net")),
        esc(&mohan_core::records::rupees_in_words(d.int("net"))), demo_note(&h), esc(&d.str_("month")), esc(&d.str_("employeeNo")),
    );
    sheet("Payslip", "A5", "", &body)
}

/// A laboratory report (table of results) or a scan report (findings and impression): `{ hospital, patient, order }`.
fn report_page(d: &Value) -> String {
    let (h, p, o) = (hospital_of(d), &d["patient"], &d["order"]);
    let lab = o.str_("kind") == "lab";
    let rep = &o["report"];
    let flag = |f: &str| match f {
        "low" => "L",
        "high" => "H",
        "critical_low" => "LL",
        "critical_high" => "HH",
        "abnormal" => "!",
        _ => "",
    };
    let results: String = o
        .arr("results")
        .iter()
        .map(|r| {
            let f = flag(&r.str_("flag"));
            let value = r.num("valueNum").map(trim_num).or(r.ostr("valueText")).unwrap_or_default();
            format!(
                "<tr><td>{}</td><td class='{}'>{} {}</td><td>{}</td><td>{}</td></tr>",
                esc(&r.str_("name")), if f.is_empty() { "" } else { "abn" }, esc(&value), f, esc(&r.str_("unit")), esc(&r.str_("refRange"))
            )
        })
        .collect();
    let done = !results.is_empty() || rep.is_object();
    let content = if lab {
        format!(
            "<table><tr><th>Test</th><th>Result</th><th>Unit</th><th>Reference range</th></tr>{results}</table>
             <div class='small' style='margin-top:2mm'>H high · L low · HH, LL critical · ! abnormal. Results are to be read with the patient’s condition.</div>"
        )
    } else {
        format!("{}{}", section("Findings", &lines(&rep.str_("findings"))), section("Impression", &lines(&rep.str_("impression"))))
    };
    let who = if lab { o.str_("completedBy") } else { rep.str_("reportedBy") };
    let when = if lab { o.ostr("completedAt") } else { rep.ostr("reportedAt") };
    let body = format!(
        "{}{}<h1>{}</h1>{}{}
         <div class='end'><div class='fu small'>{}</div><div class='sign'><div class='space'></div><div class='line'>{}</div><div class='small'>{}</div></div></div>
         <div class='foot small'><span>{} {}</span><span>{}</span></div>",
        letterhead(&h, &title_block(if lab { "Laboratory report" } else { "Imaging report" }, &[("Order", o.str_("orderNo")), ("Sample", o.str_("sampleNo"))])),
        patient_line(p, &[
            ("Asked by", o.str_("orderedBy")),
            ("Ordered", fmt_time(o.ostr("orderedAt").as_deref())),
            ("Collected", o.ostr("collectedAt").map(|t| fmt_time(Some(&t))).unwrap_or_default()),
            ("Reported", when.map(|t| fmt_time(Some(&t))).unwrap_or_default()),
        ]),
        esc(&o.str_("name")),
        if done { content } else { "<p>No result has been entered yet.</p>".to_string() },
        demo_note(&h),
        if done { "— End of report —" } else { "" },
        esc(&who),
        if lab { "Laboratory" } else { "Radiology" },
        if lab { "Lab report" } else { "Imaging report" },
        esc(&o.str_("orderNo")),
        esc(&h.str_("printFooter")),
    );
    sheet(&format!("{} {}", o.str_("name"), o.str_("orderNo")), &h.str_("rxPaper"), if done { "" } else { "NOT REPORTED" }, &body)
}

/// One register entry on the letterhead: a certificate or consent with its wording filled in, or the entry's
/// fields as a table (service report, incident report, purchase order…), with lines to sign on.
fn register_page(e: &Value) -> String {
    let pr = &e["print"];
    let (h, p, data, def) = (&pr["hospital"], &pr["patient"], &e["data"], &e["registerDef"]);
    let title = pr.str_("title");
    let fields = def.arr("fields");
    let shown = |key: &str| -> Option<String> {
        let f = fields.iter().find(|f| f.str_("key") == key)?;
        let v = &data[key];
        let text = if f.str_("kind") == "date" { v.as_str().map(fmt_day).unwrap_or_default() } else { mohan_core::registers::show(v) };
        Some(text).filter(|t| !t.trim().is_empty())
    };
    let today = fmt_day(&crate::api::now_ist().format("%Y-%m-%d").to_string());
    let content = match pr.ostr("wording") {
        Some(w) => {
            let text = mohan_core::registers::fill(&w, |k| match k {
                "patient" => p.ostr("name"),
                "age" => Some(age_text(p)).filter(|a| !a.is_empty()),
                "sex" => Some(sex_text(&p.str_("sex")).to_string()).filter(|x| !x.is_empty() && *x != "—"),
                "uhid" => p.ostr("uhid"),
                "address" => p.ostr("address"),
                "today" => Some(today.clone()),
                "number" => e.ostr("number"),
                "hospital" => h.ostr("name"),
                other => shown(other),
            });
            text.split("\n\n").filter(|para| !para.trim().is_empty()).map(|para| format!("<p style='margin:3.5mm 0;text-align:justify'>{}</p>", lines(para.trim()))).collect::<String>()
        }
        None => {
            let rows: String = fields.iter().filter_map(|f| shown(&f.str_("key")).map(|v| format!("<tr><th style='width:34%'>{}</th><td>{}</td></tr>", esc(&f.str_("label")), lines(&v)))).collect();
            format!("<table>{rows}<tr><th>Status</th><td>{}</td></tr></table>", esc(&e.str_("status")))
        }
    };
    let signs: String = pr.arr("sign").iter().filter_map(|x| x.as_str()).map(|cap| format!("<div class='sign' style='flex:1'><div class='space'></div><div class='line' style='font-weight:400;font-size:0.9em'>{}</div></div>", esc(cap))).collect();
    let body = format!(
        "{}{}<h1>{}</h1>{}{}<div class='end'>{}</div><div class='foot small'><span>{} · made by {} on {}</span><span>{}</span></div>",
        letterhead(h, &title_block(&esc(&title), &[("No.", e.str_("number")), ("Date", today.clone())])),
        if p.is_object() { patient_line(p, &[]) } else { String::new() },
        esc(&title),
        content,
        demo_note(h),
        signs,
        esc(&def.str_("name")),
        esc(&e.str_("createdBy")),
        esc(&fmt_time(e.ostr("createdAt").as_deref())),
        esc(&h.str_("printFooter")),
    );
    let mark = if e.str_("status") == "Cancelled" || e.str_("status") == "Withdrawn" { "CANCELLED" } else { "" };
    sheet(&format!("{} {}", title, e.str_("number")), "A4", mark, &body)
}

/// A print button that first asks the server for the page's data (letterhead, patient and document together).
#[component]
pub fn PrintFetch(kind: String, url: String, #[props(default)] label: Option<String>) -> Element {
    let text = label.unwrap_or_else(|| "Print".into());
    let mut busy = use_signal(|| false);
    rsx! {
        button { class: "btn btn-sm", disabled: busy(), title: format!("Print {kind}"),
            onclick: move |e| {
                e.stop_propagation();
                let (kind, url) = (kind.clone(), url.clone());
                spawn(async move {
                    busy.set(true);
                    if let Ok(d) = crate::api::get(&url).await {
                        print_html(render(&kind, &d));
                    }
                    busy.set(false);
                });
            }, "🖨 {text}" }
    }
}

/// The printable HTML for a kind of slip.
pub fn render(kind: &str, d: &Value) -> String {
    match kind {
        "prescription" => prescription_page(d),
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
        "bill" => bill_page(d),
        "receipt" => receipt_page(d),
        "payslip" => payslip_page(d),
        "report" => report_page(d),
        "register" => register_page(d),
        "deposit" => deposit_page(d),
        "discharge" => discharge_page(d),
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
