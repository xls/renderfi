//! A screen of an app, headless: a list of todos in pages from a server
//! (rf-net's mock transport), "load more", a post that shows at once and
//! is rolled back when the server refuses it, and a refresh. The port of a
//! React screen with `useInfiniteQuery` and `useMutation`.
//!
//! The mock server answers on rf-net's worker threads. To see the state
//! between a press and the answer, the test holds the server's answers
//! (`Server::hold`) and lets them go later: nothing depends on timing.

use renderfi::{Action, Ui};
use rf_net::{Client, MockResponse, MockTransport, Request};
use rf_query::{Mutation, MutationHandle, Query, QueryClient, QueryContext, QueryHandle, fetch_json, query_key};
use rf_testkit::{Driver, TestApp, css, text};
use rf_util::Json;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The server's data and a gate for its answers.
#[derive(Default)]
struct State {
    todos: Vec<(i64, String)>,
    next_id: i64,
    refuse_next_post: bool,
    held: bool,
}

#[derive(Clone, Default)]
struct Server {
    state: Arc<(Mutex<State>, Condvar)>,
}

const PAGE: usize = 3;

impl Server {
    fn new(titles: &[&str]) -> Server {
        let s = Server::default();
        {
            let mut st = s.state.0.lock().unwrap();
            for t in titles {
                st.next_id += 1;
                let id = st.next_id;
                st.todos.push((id, t.to_string()));
            }
        }
        s
    }

    /// Answers wait until `release`.
    fn hold(&self) {
        self.state.0.lock().unwrap().held = true;
    }

    fn release(&self) {
        self.state.0.lock().unwrap().held = false;
        self.state.1.notify_all();
    }

    /// On a worker thread of the mock: wait while held (10 s at most).
    fn gate(&self) -> std::sync::MutexGuard<'_, State> {
        let (lock, cond) = &*self.state;
        cond.wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(10), |s| s.held).unwrap().0
    }

    fn install(&self, mock: &MockTransport) {
        let s = self.clone();
        mock.on("GET", "/todos", move |r| {
            let st = s.gate();
            let cursor: usize = r.url.split("cursor=").nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
            let items: Vec<Json> = st.todos.iter().skip(cursor).take(PAGE).map(|(id, t)| Json::obj([("id", Json::from(*id)), ("title", Json::from(t.as_str()))])).collect();
            let next = if cursor + PAGE < st.todos.len() { Json::from(cursor + PAGE) } else { Json::Null };
            MockResponse::json(&Json::obj([("items", Json::Arr(items)), ("nextCursor", next)]))
        });
        let s = self.clone();
        mock.on("POST", "/todos", move |r| {
            let mut st = s.gate();
            if std::mem::take(&mut st.refuse_next_post) {
                return MockResponse::json(&Json::obj([("message", Json::from("The server said no"))])).status(500);
            }
            let title = Json::parse(&r.text()).unwrap().get("title").as_str().unwrap_or("").to_string();
            st.next_id += 1;
            let id = st.next_id;
            st.todos.insert(0, (id, title.clone()));
            MockResponse::json(&Json::obj([("id", Json::from(id)), ("title", Json::from(title))]))
        });
    }

    /// Another device adds a todo.
    fn add_elsewhere(&self, title: &str) {
        let mut st = self.state.0.lock().unwrap();
        st.next_id += 1;
        let id = st.next_id;
        st.todos.insert(0, (id, title.to_string()));
    }
}

const SCREEN: &str = r#"
<box id="screen" style="flex-direction: column; gap: 4; padding: 8">
  <show when={todos.isLoading}><text id="loading">Loading...</text></show>
  <show when={todos.isError}><text id="error">{todos.error.message}</text></show>
  <repeat each={todos.items} style="flex-direction: column; gap: 2">
    <text class={item.pending ? "todo pending" : "todo"}>{item.title}</text>
  </repeat>
  <show when={todos.hasNextPage}>
    <box id="more" on-click="todos.more" style="padding: 4"><text>{todos.isFetchingNextPage ? "Loading more..." : "Load more"}</text></box>
  </show>
  <box id="add" on-click="todos.add" style="padding: 4"><text>{addTodo.isPending ? "Adding..." : "Add"}</text></box>
  <box id="refresh" on-click="todos.refresh" style="padding: 4"><text>Refresh</text></box>
  <show when={addTodo.isError}><text id="toast">{addTodo.error.message}</text></show>
</box>"#;

// region: screen
/// The screen's code: the React component's hooks, one call each.
struct TodoScreen {
    client: QueryClient,
    todos: QueryHandle,
    add: MutationHandle,
}

impl TodoScreen {
    fn new(api: &Client) -> TodoScreen {
        let mut client = QueryClient::new();
        // const todos = useInfiniteQuery({
        //   queryKey: ["todos"],
        //   queryFn: ({ pageParam }) => api.get(`todos?cursor=${pageParam}`),
        //   initialPageParam: 0,
        //   getNextPageParam: last => last.nextCursor,
        // })
        let list_api = api.clone();
        let todos = Query::new(query_key!["todos"], move |ctx: QueryContext| {
            let cursor = ctx.page_param.to_string();
            fetch_json(&list_api, Request::get("todos").query(&[("cursor", cursor)]))
        })
        .infinite(0, |last, _pages, _param| Some(last.get("nextCursor").clone()))
        .items("items"); // markup: <repeat each={todos.items}>
        let todos = client.use_infinite_query("todos", todos);

        // const addTodo = useMutation({
        //   mutationFn: todo => api.post("todos", todo),
        //   onMutate: async todo => {
        //     await queryClient.cancelQueries({ queryKey: ["todos"] })
        //     const before = queryClient.getQueryData(["todos"])
        //     queryClient.setQueryData(["todos"], old => withFirst(old, { ...todo, id: "new", pending: true }))
        //     return { before }
        //   },
        //   onError: (err, todo, ctx) => queryClient.setQueryData(["todos"], ctx.before),
        //   onSettled: () => queryClient.invalidateQueries({ queryKey: ["todos"] }),
        // })
        let post_api = api.clone();
        let add = Mutation::new(move |todo: Json| fetch_json(&post_api, Request::post("todos").json(&todo)))
            .on_mutate(|qc, todo| {
                qc.cancel_queries(query_key!["todos"]);
                let before = qc.get_query_data(&query_key!["todos"]).cloned().unwrap_or_default();
                let mut row = todo.clone();
                row.set("id", "new").set("pending", true);
                qc.set_query_data(query_key!["todos"], |old| old.map(|d| with_first(d, row)));
                Json::obj([("before", before)])
            })
            .on_error(|qc, _err, _todo, ctx| {
                let before = ctx.get("before").clone();
                qc.set_query_data(query_key!["todos"], |_| Some(before));
            })
            .on_settled(|qc, _data, _err, _todo, _ctx| qc.invalidate_queries(query_key!["todos"]));
        let add = client.use_mutation("addTodo", add);
        TodoScreen { client, todos, add }
    }
}

/// `{ ...old, pages: [{ ...first, items: [item, ...first.items] }, ...rest] }`
fn with_first(old: &Json, item: Json) -> Json {
    let mut data = old.clone();
    if let Json::Obj(fields) = &mut data
        && let Some((_, Json::Arr(pages))) = fields.iter_mut().find(|(k, _)| k == "pages")
        && let Some(first) = pages.first_mut()
    {
        let mut items = first.get("items").items().to_vec();
        items.insert(0, item);
        first.set("items", Json::Arr(items));
    }
    data
}

/// The app's loop, as rf-testkit runs it: each frame polls the client
/// before the UI is drawn, and the actions of the markup call the hooks'
/// functions.
impl Driver for TodoScreen {
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.client.poll(ui)
    }

    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        match &*action.name {
            "todos.more" => {
                self.client.fetch_next_page(self.todos);
            }
            "todos.add" => {
                let title = ui.data("draft").and_then(|v| v.as_str()).unwrap_or("").to_string();
                self.client.mutate(self.add, Json::obj([("title", Json::from(title))]));
            }
            "todos.refresh" => self.client.invalidate_queries(query_key!["todos"]),
            _ => {}
        }
    }

    fn wake_at(&self) -> Option<f64> {
        self.client.wake_at()
    }
}

/// Wait until the queries settle, then draw a frame.
fn settle(app: &mut TestApp<TodoScreen>) {
    assert!(app.app.client.settle(&mut app.ui), "the queries did not settle");
    app.frame();
}
// endregion

fn titles(app: &TestApp<TodoScreen>) -> Vec<String> {
    let n = app.count(&css(".todo"));
    (0..n).map(|i| app.text(&css(".todo").nth(i))).collect()
}

#[test]
fn a_screen_lists_pages_posts_optimistically_rolls_back_and_refreshes() {
    let server = Server::new(&["Milk", "Bread", "Eggs", "Tea", "Rice"]);
    let mock = MockTransport::new();
    server.install(&mock);
    let api = Client::with_transport(mock.clone()).base_url("http://api.test/");

    let mut ui = Ui::new();
    let root = ui.load_markup(SCREEN).unwrap();
    ui.set_root(root).unwrap();
    // the first frame mounts the query: loading while the server holds its answer
    server.hold();
    let mut app = TestApp::new(ui, TodoScreen::new(&api), (400.0, 600.0));
    app.expect(css("#loading")).visible();
    server.release();
    settle(&mut app);
    assert_eq!(app.count(&css("#loading")), 0);
    assert_eq!(titles(&app), ["Milk", "Bread", "Eggs"]);

    // load more: the second page is the last
    app.click(css("#more"));
    settle(&mut app);
    assert_eq!(titles(&app), ["Milk", "Bread", "Eggs", "Tea", "Rice"]);
    assert_eq!(app.count(&css("#more")), 0);

    // a post shows at once, marked pending, before the server answers
    app.ui.set_data("draft", "Call Ann");
    server.hold();
    app.click(css("#add"));
    assert_eq!(titles(&app)[0], "Call Ann");
    assert_eq!(app.count(&css(".todo.pending")), 1);
    app.expect(text("Adding...")).visible();
    server.release();
    settle(&mut app);
    // the answer came, and the list was read again (both pages): the real row
    assert_eq!(titles(&app), ["Call Ann", "Milk", "Bread", "Eggs", "Tea", "Rice"]);
    assert_eq!(app.count(&css(".todo.pending")), 0);
    assert_eq!(app.ui.list_keys("todos.items")[0], "6");

    // the server refuses a post: the row goes away again and the error shows
    let gets_before = mock.requests().iter().filter(|r| r.method == "GET").count();
    server.state.0.lock().unwrap().refuse_next_post = true;
    app.ui.set_data("draft", "Bad one");
    server.hold();
    app.click(css("#add"));
    assert_eq!(titles(&app)[0], "Bad one");
    server.release();
    settle(&mut app);
    assert_eq!(titles(&app), ["Call Ann", "Milk", "Bread", "Eggs", "Tea", "Rice"]);
    assert_eq!(app.text(&css("#toast")), "The server said no");
    // onSettled invalidated the list after the error too: both pages again
    assert_eq!(mock.requests().iter().filter(|r| r.method == "GET").count(), gets_before + 2);

    // another device adds a todo; a refresh (invalidateQueries) shows it
    server.add_elsewhere("From the phone");
    app.click(css("#refresh"));
    settle(&mut app);
    // (an infinite query reads again as many pages as it had: two)
    assert_eq!(titles(&app)[0], "From the phone");
    assert_eq!(titles(&app).len(), 6);
    app.click(css("#more"));
    settle(&mut app);
    assert_eq!(titles(&app).len(), 7);
    // idle: no timer is left, so the app's loop sleeps
    assert_eq!(app.app.client.wake_at(), None);
}
