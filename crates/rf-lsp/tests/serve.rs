//! The language server for RFML and CSS (`rf_lsp::serve`): what it
//! answers to a client, message by message.

use renderfi::Ui;
use rf_lsp::serve::{Server, run};
use rf_util::Json;

fn ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    ui
}

fn request(id: i64, method: &str, params: Json) -> Json {
    Json::obj([("jsonrpc", Json::from("2.0")), ("id", Json::Int(id)), ("method", method.into()), ("params", params)])
}

fn notify(method: &str, params: Json) -> Json {
    Json::obj([("jsonrpc", Json::from("2.0")), ("method", method.into()), ("params", params)])
}

fn open(server: &mut Server, ui: &mut Ui, uri: &str, language: &str, text: &str) {
    let doc = Json::obj([("uri", Json::from(uri)), ("languageId", language.into()), ("version", Json::Int(1)), ("text", text.into())]);
    assert!(server.handle(ui, &notify("textDocument/didOpen", Json::obj([("textDocument", doc)]))).is_none());
}

fn at(uri: &str, line: usize, character: usize) -> Json {
    Json::obj([("textDocument", Json::obj([("uri", Json::from(uri))])), ("position", Json::obj([("line", Json::from(line)), ("character", Json::from(character))]))])
}

fn labels(answer: &Json) -> Vec<&str> {
    answer.get("result").get("items").items().iter().filter_map(|i| i.get("label").as_str()).collect()
}

fn item<'a>(answer: &'a Json, label: &str) -> &'a Json {
    answer.get("result").get("items").items().iter().find(|i| i.get("label").as_str() == Some(label)).unwrap_or_else(|| panic!("no item {label}"))
}

#[test]
fn completion_hover_and_colors() {
    let (mut ui, mut server) = (ui(), Server::new());
    let init = server.handle(&mut ui, &request(1, "initialize", Json::obj([("clientInfo", Json::obj([("name", Json::from("Visual Studio Code"))]))]))).unwrap();
    let caps = init.get("result").get("capabilities");
    assert_eq!(caps.get("textDocumentSync").as_i64(), Some(1));
    assert_eq!(caps.get("hoverProvider").as_bool(), Some(true));
    assert_eq!(caps.get("colorProvider").as_bool(), Some(true));
    assert!(caps.get("completionProvider").get("triggerCharacters").items().iter().any(|t| t.as_str() == Some("<")));
    assert!(server.handle(&mut ui, &notify("initialized", Json::obj::<&str>([]))).is_none());

    let css = "file:///app/theme.css";
    let page = "file:///app/main.rfml";
    open(&mut server, &mut ui, css, "css", ":root { --accent: #4a8cff }\n.card {\n  color: var(--accent);\n  align-items: \n  border: 1px solid rgb(255 0 0 / 0.5);\n}\n");
    open(&mut server, &mut ui, page, "", "<box class=\"shell\">\n  <slider \n  <é/><\n</box>\n");

    // markup: tags (after a character of two UTF-16 units... one here) and attributes
    let tags = server.handle(&mut ui, &request(2, "textDocument/completion", at(page, 2, 7))).unwrap();
    assert!(labels(&tags).contains(&"slider") && labels(&tags).contains(&"code-editor"), "{:?}", &labels(&tags)[..8]);
    let slider = item(&tags, "slider");
    assert_eq!(slider.get("kind").as_i64(), Some(7));
    assert!(slider.get("documentation").as_str().unwrap().starts_with("<slider>  widget"));
    let range = slider.get("textEdit").get("range");
    assert_eq!((range.get("start").get("character").as_i64(), range.get("end").get("character").as_i64()), (Some(7), Some(7)));
    let attrs = server.handle(&mut ui, &request(3, "textDocument/completion", at(page, 1, 10))).unwrap();
    let value = item(&attrs, "value");
    assert_eq!(value.get("textEdit").get("newText").as_str(), Some("value=\"$0\""), "a snippet: the caret goes between the quotes");
    assert_eq!(value.get("insertTextFormat").as_i64(), Some(2));
    assert_eq!(value.get("command").get("command").as_str(), Some("editor.action.triggerSuggest"));
    assert_eq!(value.get("detail").as_str(), Some("float"));

    // CSS: the words of a property, the variables of the sheet, the
    // classes of the markup document
    let values = server.handle(&mut ui, &request(4, "textDocument/completion", at(css, 3, 15))).unwrap();
    assert!(labels(&values).contains(&"center") && labels(&values).contains(&"flex-start"));
    assert!(!labels(&values).contains(&"Pick a color..."), "the editor has its own picker");
    let text = ":root { --accent: #4a8cff }\n.card { color: var(--) }\n.\n";
    let change = Json::obj([("textDocument", Json::obj([("uri", Json::from(css)), ("version", Json::Int(2))])), ("contentChanges", Json::arr([Json::obj([("text", Json::from(text))])]))]);
    assert!(server.handle(&mut ui, &notify("textDocument/didChange", change)).is_none());
    let vars = server.handle(&mut ui, &request(5, "textDocument/completion", at(css, 1, 21))).unwrap();
    let accent = item(&vars, "--accent");
    assert_eq!((accent.get("kind").as_i64(), accent.get("detail").as_str()), (Some(6), Some("#4a8cff")));
    let classes = server.handle(&mut ui, &request(6, "textDocument/completion", at(css, 2, 1))).unwrap();
    assert!(labels(&classes).contains(&"shell"), "{:?}", labels(&classes));

    // hover
    let hover = server.handle(&mut ui, &request(7, "textDocument/hover", at(page, 1, 5))).unwrap();
    assert!(hover.get("result").get("contents").get("value").as_str().unwrap().starts_with("<slider>  widget"));
    assert_eq!(hover.get("result").get("range").get("start").get("character").as_i64(), Some(3));
    let none = server.handle(&mut ui, &request(8, "textDocument/hover", at(page, 0, 0))).unwrap();
    assert!(none.get("result").is_null());

    // the colors of a document, and the texts for a picked color
    open(&mut server, &mut ui, "file:///app/colors.css", "css", ".a {\n  color: #ff0000;\n  border: 1px solid rgb(0 255 0 / 0.5);\n  background-color: var(--accent);\n}\n");
    let colors = server.handle(&mut ui, &request(9, "textDocument/documentColor", Json::obj([("textDocument", Json::obj([("uri", Json::from("file:///app/colors.css"))]))]))).unwrap();
    let found: Vec<(i64, i64, i64, [f64; 4])> = colors
        .get("result")
        .items()
        .iter()
        .map(|c| {
            let (r, col) = (c.get("range"), c.get("color"));
            let ch = |n: &str| (col.get(n).as_f64().unwrap() * 255.0).round() / 255.0;
            (r.get("start").get("line").as_i64().unwrap(), r.get("start").get("character").as_i64().unwrap(), r.get("end").get("character").as_i64().unwrap(), [ch("red"), ch("green"), ch("blue"), (col.get("alpha").as_f64().unwrap() * 100.0).round() / 100.0])
        })
        .collect();
    assert_eq!(found[0], (1, 9, 16, [1.0, 0.0, 0.0, 1.0]));
    assert_eq!(found[1], (2, 20, 38, [0.0, 1.0, 0.0, 0.5]));
    assert_eq!((found[2].0, found[2].1, found[2].2), (3, 20, 33), "a variable that is a color");
    assert_eq!(found.len(), 3);
    let range = |line: i64, a: i64, b: i64| Json::obj([("start", Json::obj([("line", Json::Int(line)), ("character", Json::Int(a))])), ("end", Json::obj([("line", Json::Int(line)), ("character", Json::Int(b))]))]);
    let blue = Json::obj([("red", Json::Num(0.0)), ("green", Json::Num(0.0)), ("blue", Json::Num(1.0)), ("alpha", Json::Num(1.0))]);
    let ask = |r: Json| Json::obj([("textDocument", Json::obj([("uri", Json::from("file:///app/colors.css"))])), ("color", blue.clone()), ("range", r)]);
    let shown = server.handle(&mut ui, &request(10, "textDocument/colorPresentation", ask(range(1, 9, 16)))).unwrap();
    let texts: Vec<&str> = shown.get("result").items().iter().filter_map(|p| p.get("label").as_str()).collect();
    assert_eq!(texts, ["#0000ff", "rgb(0 0 255)", "hsl(240 100% 50%)", "hwb(240 0% 0%)", "oklch(0.452 0.3132 264.05)"]);
    assert_eq!(shown.get("result").items()[0].get("textEdit").get("newText").as_str(), Some("#0000ff"));
    // the value's own notation comes first
    let shown = server.handle(&mut ui, &request(11, "textDocument/colorPresentation", ask(range(2, 20, 38)))).unwrap();
    assert_eq!(shown.get("result").items()[0].get("label").as_str(), Some("rgb(0 0 255)"));

    // a request the server does not know gets an error; a notification no answer
    let unknown = server.handle(&mut ui, &request(12, "textDocument/formatting", Json::Null)).unwrap();
    assert_eq!(unknown.get("error").get("code").as_i64(), Some(-32601));
    assert!(server.handle(&mut ui, &notify("$/setTrace", Json::Null)).is_none());
    // a closed stylesheet is no stylesheet of the UI any more
    assert!(ui.stylesheet_names().any(|n| n == css));
    server.handle(&mut ui, &notify("textDocument/didClose", Json::obj([("textDocument", Json::obj([("uri", Json::from(css))]))])));
    assert!(!ui.stylesheet_names().any(|n| n == css));
}

#[test]
fn a_session_over_a_stream() {
    let mut ui = ui();
    let mut input = Vec::new();
    let mut send = |m: Json| rf_lsp::framing::write_message(&mut input, &m.to_string()).unwrap();
    send(request(1, "initialize", Json::obj::<&str>([])));
    let doc = Json::obj([("uri", Json::from("file:///a.css")), ("languageId", "css".into()), ("version", Json::Int(1)), ("text", ".a { display: ".into())]);
    send(notify("textDocument/didOpen", Json::obj([("textDocument", doc)])));
    send(request(2, "textDocument/completion", at("file:///a.css", 0, 14)));
    send(request(3, "shutdown", Json::Null));
    send(notify("exit", Json::Null));
    let mut output = Vec::new();
    let clean = run(&mut ui, &mut std::io::Cursor::new(input), &mut output).unwrap();
    assert!(clean, "shutdown came before exit");
    let mut reader = std::io::Cursor::new(output);
    let mut answers = Vec::new();
    while let Some(body) = rf_lsp::framing::read_message(&mut reader).unwrap() {
        answers.push(Json::parse(std::str::from_utf8(&body).unwrap()).unwrap());
    }
    assert_eq!(answers.iter().map(|a| a.get("id").as_i64()).collect::<Vec<_>>(), [Some(1), Some(2), Some(3)]);
    assert_eq!(answers[0].get("result").get("serverInfo").get("name").as_str(), Some("rfml-language-server"));
    assert!(labels(&answers[1]).contains(&"flex") && labels(&answers[1]).contains(&"none"));
    // no command for a client that is not VS Code
    assert!(answers[1].get("result").get("items").items().iter().all(|i| i.get("command").is_null()));
    assert!(answers[2].get("result").is_null());
}
