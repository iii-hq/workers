//! Which groups a palette shows, in which order, and what leads.

use iii_palette::list::{List, Query, list};
use iii_palette::row::{Kind, Row, Snippet};

fn row(kind: Kind, title: &str) -> Row {
    Row::new(title, kind, title)
}

fn with(row: Row, detail: &str, keywords: &[&str]) -> Row {
    Row {
        detail: Some(detail.into()),
        keywords: keywords.iter().map(|word| word.to_string()).collect(),
        ..row
    }
}

/// What the app offers and the engine has, in the order they come.
fn rows() -> Vec<Row> {
    vec![
        with(row(Kind::Command, "New window"), "dev", &["tmux create"]),
        with(row(Kind::Command, "Change theme"), "Dark", &["appearance"]),
        row(Kind::Command, "Chat settings"),
        row(Kind::Page, "Home"),
        row(Kind::Page, "Chat"),
        row(Kind::Page, "Settings"),
        row(Kind::Workspace, "api-server"),
        row(Kind::Chat, "Fix the server"),
        row(Kind::Chat, "Chat about themes"),
        row(Kind::Worker, "session-manager"),
        row(Kind::Worker, "state"),
        row(Kind::Function, "session::list"),
        row(Kind::Function, "state::get"),
    ]
}

fn shows(list: &List) -> Vec<String> {
    let groups = list.groups.iter().map(|group| {
        let titles: Vec<_> = group.rows.iter().map(|row| row.title.as_str()).collect();
        format!("{}: {}", group.title, titles.join(", "))
    });
    groups.collect()
}

fn typed(text: &str) -> List {
    list(&Query::read(text, None), rows(), vec![], &[], 50)
}

fn opened(recent: &[&str]) -> List {
    let recent: Vec<_> = recent.iter().map(|id| id.to_string()).collect();
    list(&Query::read("", None), rows(), vec![], &recent, 50)
}

#[test]
fn what_was_picked_last_leads_and_is_not_said_twice() {
    let list = opened(&["Change theme", "gone", "state", "Chat"]);
    assert_eq!(
        shows(&list),
        [
            // A worker too, which the list that just opened leaves out.
            "Recent: Change theme, state, Chat",
            "Pages: Home, Settings",
            "Workspaces: api-server",
            "Chats: Fix the server, Chat about themes",
            "Commands: New window, Chat settings",
        ]
    );
    assert_eq!(list.counts[&Kind::Worker], 2, "what is not listed is said");
}

#[test]
fn ten_of_what_was_picked_and_a_glimpse_of_what_there_is_a_lot_of() {
    let named = |kind, name: &str| {
        let row = |nth| row(kind, &format!("{name} {nth}"));
        (0..30).map(row).collect::<Vec<_>>()
    };
    let rows = [
        named(Kind::Page, "page"),
        named(Kind::Chat, "chat"),
        named(Kind::Workspace, "tab"),
    ];
    let recent: Vec<_> = (0..15).map(|nth| format!("page {nth}")).collect();
    let sizes = |list: List| {
        let groups = list.groups.iter();
        groups.map(|g| g.rows.len()).collect::<Vec<_>>()
    };
    let all = |typed, kinds| {
        list(
            &Query::read(typed, kinds),
            rows.concat(),
            vec![],
            &recent,
            25,
        )
    };
    assert_eq!(sizes(all("", None)), [10, 20, 8, 8]);
    assert_eq!(sizes(all("", Some(vec![Kind::Chat]))), [25], "a filter");
    assert_eq!(sizes(all("chat", None)), [25], "typed");
}

#[test]
fn the_kinds_come_in_a_fixed_order_and_the_best_match_leads() {
    assert_eq!(
        shows(&typed("server")),
        [
            // Both by a word's start: the one of the first group leads it.
            "Workspaces: api-server",
            "Chats: Fix the server",
        ]
    );
    assert_eq!(
        shows(&typed("change theme")),
        ["Commands: Change theme"],
        "alone in its group there is no head for the best"
    );
    // Found through "session", which means the same.
    assert_eq!(
        shows(&typed("chat")),
        [
            "Pages: Chat",
            "Chats: Chat about themes",
            "Workers: session-manager",
            "Commands: Chat settings",
        ]
    );
    assert_eq!(
        shows(&typed("new win")),
        ["Commands: New window"],
        "functions are asked for"
    );
}

#[test]
fn a_weaker_group_does_not_bury_the_best_match() {
    let rows = vec![
        with(row(Kind::Page, "Kanban"), "", &["new tickets land here"]),
        row(Kind::Command, "New ticket"),
        row(Kind::Command, "New ticket from this chat"),
    ];
    let none = list(
        &Query::read("new ticket", None),
        rows.clone(),
        vec![],
        &[],
        0,
    );
    assert_eq!((none.groups.len(), none.counts.len()), (0, 2));
    let list = list(&Query::read("new ticket", None), rows, vec![], &[], 50);
    assert_eq!(
        shows(&list),
        [
            "Best match: New ticket",
            "Pages: Kanban",
            "Commands: New ticket from this chat",
        ]
    );
}

#[test]
fn a_first_character_or_a_filter_chooses_the_kinds() {
    let filtered = |typed, kinds: &[Kind]| {
        let query = Query::read(typed, Some(kinds.to_vec()));
        shows(&list(&query, rows(), vec![], &["Chat".into()], 50))
    };
    let commands = ["Commands: New window, Change theme, Chat settings"];
    assert_eq!(shows(&typed(">")), commands);
    assert_eq!(shows(&typed("/")), commands);
    assert_eq!(shows(&typed("> theme")), ["Commands: Change theme"]);
    assert_eq!(shows(&typed("@chat")), ["Chats: Chat about themes"]);
    assert_eq!(shows(&typed("#chat")), [""; 0]);
    assert_eq!(
        filtered("", &[Kind::Worker]),
        ["Workers: session-manager, state"]
    );
    assert_eq!(
        filtered("stget", &[Kind::Function]),
        ["Functions: state::get"]
    );
    // The kinds were chosen: the character is of the text.
    assert_eq!(filtered("/theme", &[Kind::Command]), [""; 0]);
}

#[test]
fn a_filter_is_told_what_it_would_find() {
    let counts = typed("state").counts;
    assert_eq!(counts[&Kind::Worker], 1);
    assert_eq!(counts[&Kind::Function], 1);
    assert_eq!(counts.get(&Kind::Page), None);
}

#[test]
fn of_two_rows_with_an_id_the_callers_stays() {
    let mine = Row::new("worker:state", Kind::Page, "Mine");
    let theirs = Row::new("worker:state", Kind::Worker, "Theirs");
    let list = list(&Query::read("", None), vec![mine, theirs], vec![], &[], 50);
    assert_eq!(shows(&list), ["Pages: Mine"]);
}

#[test]
fn chats_found_by_what_was_said_move_nothing() {
    let said = |id: &str| Row {
        snippet: Some(Snippet {
            text: "the theme is dark".into(),
            ranges: vec![[4, 9]],
        }),
        ..row(Kind::Chat, id)
    };
    let query = Query::read("theme", None);
    let found = vec![said("An old one"), said("Chat about themes")];
    let after = list(&query, rows(), found, &[], 50);
    let themes = "Commands: Change theme";
    assert_eq!(shows(&typed("theme")), ["Chats: Chat about themes", themes]);
    assert_eq!(
        shows(&after),
        ["Chats: Chat about themes, An old one", themes]
    );
    let chats = &after.groups[0].rows;
    assert!(chats.iter().all(|chat| chat.snippet.is_some()));
    assert_eq!(chats[0].title_ranges, [[11, 16]], "lit in its title still");

    // The only row there was is not a best match for having company.
    let (query, one) = (Query::read("new ticket", None), "New ticket");
    let rows = || vec![row(Kind::Command, one)];
    let before = list(&query, rows(), vec![], &[], 50);
    assert_eq!(shows(&before), ["Commands: New ticket"]);
    let after = list(&query, rows(), vec![said("An old one")], &[], 50);
    assert_eq!(shows(&after), ["Chats: An old one", "Commands: New ticket"]);
}
