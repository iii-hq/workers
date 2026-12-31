//! What of a page is compared, and what is not.

use super::*;

fn part(selector: Option<&str>) -> Part {
    Part {
        url: "https://site.test/".into(),
        selector: selector.map(Into::into),
        ignore: Vec::new(),
        text_appears: None,
        text_disappears: None,
    }
}

fn html(text: &str) -> Body {
    Body {
        html: true,
        text: text.into(),
        validators: Default::default(),
    }
}

fn lines(page: &str) -> Vec<String> {
    read(&html(page), &part(None)).unwrap().lines
}

#[test]
fn what_nobody_reads_makes_no_difference() {
    let page = |nonce: &str, ad: &str| {
        format!(
            "<html><!-- built {nonce} --><SCRIPT nonce='{nonce}'>if (a<b) x('</div>{nonce}')</SCRIPT>\
             <style>.{nonce}{{}}</style><body><input type=hidden value={nonce}>\
             <div class='box ad'>{ad}</div><iframe src=/{nonce}>{ad}</iframe>\
             <h1>Tickets</h1><p>On sale soon</p></body></html>"
        )
    };
    assert_eq!(lines(&page("a1", "Buy shoes")), ["Tickets", "On sale soon"]);
    assert_eq!(
        lines(&page("a1", "Buy shoes")),
        lines(&page("b2", "Buy hats"))
    );
}

// Prevents: a part with a `<br/>` in it, as React writes every line break,
// counting as empty: a watch of it would not start, or would tell that all of
// it went.
#[test]
fn a_line_break_empties_no_element_around_it() {
    for br in ["<br>", "<BR>", "<br/>", "<br />", "<br class=x/>", "<hr/>"] {
        let page = html(&format!(
            "<main><section id=hero><H1>World Fair{br}<b>Returns</b></h1><p>Tickets soon</p></section>\
             <div class=ad>Buy{br}shoes</div><p>Contact</p></main>"
        ));
        let hero = read(&page, &part(Some("#hero"))).unwrap();
        assert_eq!(
            hero.lines,
            ["World Fair", "Returns", "Tickets soon"],
            "{br}"
        );
        let whole = read(&page, &part(None)).unwrap();
        let left = ["World Fair", "Returns", "Tickets soon", "Contact"];
        assert_eq!(whole.lines, left, "{br}");
    }
}

// Prevents: the rest of a page lost behind a `<` that is only text in an
// attribute, or what is hidden in a template told as a change.
#[test]
fn a_tag_ends_where_a_browser_ends_it() {
    for (page, reads) in [
        (
            r#"<div title="<script>">Stock</div><p>Sold out</p>"#,
            vec!["Stock", "Sold out"],
        ),
        (
            "<p data-x = 'a > b </p>'>Stock</p><p>Sold out</p>",
            vec!["Stock", "Sold out"],
        ),
        (
            "<p class=it's>Stock</p><p>Sold out</p>",
            vec!["Stock", "Sold out"],
        ),
        (
            "<template><template>inner</template>noise</template><p>Stock</p>",
            vec!["Stock"],
        ),
        (
            "<svg><svg/><svg><text>a</text></svg>noise</svg><p>Stock</p>",
            vec!["Stock"],
        ),
        (
            "<script>if (a<b) x = '<script>'</script><p>Stock</p>",
            vec!["Stock"],
        ),
        (
            "<svg-chart>Stock</svg-chart ><p>Sold out</p\n>",
            vec!["Stock", "Sold out"],
        ),
        ("<p>Stock</p><template><p>never closed", vec!["Stock"]),
    ] {
        assert_eq!(lines(page), reads, "{page}");
    }
}

#[test]
fn the_clock_and_the_counter_of_a_page_make_no_difference() {
    for (a, b) in [
        ("Posted 3 minutes ago by Ada", "Posted an hour ago by Ada"),
        ("Updated just now", "Updated 5 min ago"),
        ("vor 3 Minuten", "vor 2 Stunden"),
        ("1,204 views", "1.3k views"),
        ("17 online", "18 online"),
        ("Ada · 1,204 views · Berlin", "Ada · 1,310 views · Berlin"),
        ("10 views | 3 users online", "11 views | 4 users online"),
        ("Last updated 14:03", "Last updated 14:18"),
        ("Ada · Updated 14:03", "Ada · Updated 14:18"),
        (
            "Last updated: 24 December 2026, 10:33 UTC",
            "Last updated: 2 January 2027, 09:01 UTC",
        ),
        (
            "Page generated 2026-12-24T10:33:07Z",
            "Page generated 2026-12-25T00:01:02Z",
        ),
        (
            "Zuletzt aktualisiert: 24.12.2026, 10:33 Uhr",
            "Zuletzt aktualisiert: 25.12.2026, 08:15 Uhr",
        ),
    ] {
        assert_eq!(steady(a, false), steady(b, false));
    }
}

#[test]
fn any_other_number_is_news() {
    for (a, b) in [
        (
            "\"next_slot\": \"2026-12-24T10:00:00Z\",",
            "\"next_slot\": \"2026-12-25T10:00:00Z\",",
        ),
        ("Starts 2026-12-24 10:00:00", "Starts 2026-12-25 10:00:00"),
        (
            "Tickets available as of 3 January 2027",
            "Tickets available as of 4 January 2027",
        ),
        ("Price updated: 1,299.00", "Price updated: 1,199.00"),
        ("Starts 10:00:00", "Starts 11:00:00"),
        ("Departure updated: 14:03", "Departure updated: 14:20"),
        ("Last updated 3 January 2027", "Last updated 4 January 2027"),
        (
            "Last updated 14:03, 3 rooms left",
            "Last updated 14:03, 2 rooms left",
        ),
        ("Capacity: 500 visitors", "Capacity: 600 visitors"),
        ("3 online courses", "2 online courses"),
        ("10 shares", "12 shares"),
        ("$10", "$12"),
        ("3 left", "2 left"),
        ("Version 1.2", "Version 1.3"),
        ("Opens 24 December", "Opens 2 January"),
        ("Doors 19:00", "Doors 20:00"),
        ("Updated: 3 rooms left", "Updated: 2 rooms left"),
    ] {
        assert_ne!(steady(a, false), steady(b, false));
    }
}

#[test]
fn in_a_chosen_part_and_in_json_only_relative_times_are_left_out() {
    let chosen = |text: &str| {
        let page = html(&format!("<p id=n>{text}</p>"));
        read(&page, &part(Some("#n"))).unwrap().lines
    };
    let json = |text: &str| {
        let body = Body {
            html: false,
            text: format!("[\"{text}\"]"),
            validators: Default::default(),
        };
        read(&body, &part(None)).unwrap().lines
    };
    for (a, b) in [
        ("1 views", "2 views"),
        ("Last updated 14:03", "Last updated 14:18"),
    ] {
        assert_ne!(chosen(a), chosen(b));
        assert_ne!(json(a), json(b));
        assert_eq!(lines(&format!("<p>{a}</p>")), lines(&format!("<p>{b}</p>")));
    }
    let (a, b) = ("3 minutes ago", "4 minutes ago");
    assert_eq!(chosen(a), chosen(b));
    assert_eq!(json(a), json(b));
}

#[test]
fn listings_with_the_class_of_an_advertisement_are_there_with_a_selector() {
    let page = html(
        "<body><ul id=\"results\"><li class=\"ad\">Bike</li><li class=\"ad\">Boat</li></ul>\
         <p>Contact</p></body>",
    );
    let seen = |selector| read(&page, &part(selector)).unwrap().lines;
    assert_eq!(seen(None), ["Contact"]);
    assert_eq!(seen(Some("#results")), ["Bike", "Boat"]);
    assert_eq!(seen(Some(".ad")), ["Bike", "Boat"]);
    assert_eq!(seen(Some("body")), ["Bike", "Boat", "Contact"]);
}

#[test]
fn an_unfinished_tag_ends_the_reading() {
    let start = std::time::Instant::now();
    for end in ["", "/", "/>", ">"] {
        let page = format!("<p>Stock</p><svg>{}{end}", "<svg ".repeat(200_000));
        assert_eq!(lines(&page), ["Stock"], "{end}");
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn a_page_of_ampersands_is_read_in_no_time() {
    let page = "&".repeat(1024 * 1024);
    let start = std::time::Instant::now();
    assert_eq!(decode(&page), page);
    // Searched to its end at every `&`, it took about half a minute.
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(decode("&#x1F600; &unknownname; &;"), "😀 &unknownname; &;");
}

#[test]
fn a_selector_and_ignore_narrow_the_page() {
    let page = "<nav>Menu</nav><div id=stock>Sold out <b class=hint>Hurry</b></div><p>Else</p>";
    let mut narrow = part(Some("#stock"));
    assert_eq!(
        read(&html(page), &narrow).unwrap().lines,
        ["Sold out Hurry"]
    );
    narrow.ignore = vec![".hint".into()];
    assert_eq!(read(&html(page), &narrow).unwrap().lines, ["Sold out"]);
    let gone = read(&html(page), &part(Some("#price"))).unwrap();
    assert!(gone.characters == 0 && gone.lines.is_empty());
}

#[test]
fn cells_and_references_read_as_on_the_page() {
    let page =
        "<table><tr><td>Bread &amp; butter</td><td>&#8364;&nbsp;3</td></tr></table>&unknown; &";
    assert_eq!(lines(page), ["Bread & butter € 3", "&unknown; &"]);
}

#[test]
fn lines_break_where_a_browser_breaks_them() {
    let one = "<DIV>Intro<P>A long\n sentence, <b>bold</b>.</P></DIV><ul><li>x<li>y</ul>";
    let two = "<DIV>Intro\n<P>A long sentence,\n<b>bold</b>.\n</P></DIV>\n<ul><li>x\n<li>y</ul>";
    assert_eq!(lines(one), ["Intro", "A long sentence, bold.", "x", "y"]);
    assert_eq!(lines(one), lines(two));
    assert_eq!(lines("<pre>a\nb</pre><p>c\nd</p>"), ["a", "b", "c d"]);
}

#[test]
fn a_long_list_without_closing_tags_is_read() {
    let page = format!("<ul>{}</ul>", "<li>item".repeat(1_000));
    assert_eq!(lines(&page).len(), 1_000);
}

#[test]
fn json_is_compared_value_by_value() {
    let json = Body {
        html: false,
        text: r#"{"b":1,"a":"x"}"#.into(),
        validators: Default::default(),
    };
    let read = read(&json, &part(None)).unwrap();
    assert_eq!(read.lines, ["{", "\"a\": \"x\",", "\"b\": 1", "}"]);
    assert!(super::read(&json, &part(Some("p"))).is_err());
}

#[test]
fn a_watch_about_texts_compares_only_those() {
    let mut about = part(None);
    about.text_appears = Some("In  STOCK".into());
    about.text_disappears = Some("Sold out".into());
    let there = read(&html("<p>Now in</p><p>stock: 3 left</p>"), &about).unwrap();
    assert_eq!(there.lines, ["In  STOCK"]);
    let not = read(&html("<p>Sold out</p>"), &about).unwrap();
    assert_eq!(not.lines, ["Sold out"]);
}

#[test]
fn what_nobody_sees_is_left_out() {
    assert_eq!(
        lines("<p>In\u{200b}visible\u{e0041}\u{202e} text</p>"),
        ["Invisible text"]
    );
}

#[test]
fn a_page_nobody_can_read_is_an_error() {
    let empty = html("<div id=root></div><script>render()</script>");
    assert!(read(&empty, &part(None)).unwrap_err().contains("scripts"));
    let long = html(&format!("<p>{}</p>", "word ".repeat(60_000)));
    assert!(read(&long, &part(None)).unwrap_err().contains("selector"));
}
