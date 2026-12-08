// A small React app: the source that rf-port reads next to a capture of it
// (capture.html). tests/fixtures.rs checks what rf-port makes of the two.
// region: app
import { useState } from "react";
import "./app.css";

function TaskRow({ task, onToggle }) {
  return (
    <li className={task.done ? "task done" : "task"}>
      <label>
        <input type="checkbox" checked={task.done} onChange={() => onToggle(task.id)} />
        <span className="title">{task.title}</span>
      </label>
      {task.due && <small className="due">due {task.due}</small>}
    </li>
  );
}

export default function App() {
  const [tasks, setTasks] = useState([]);
  const [draft, setDraft] = useState("");
  const add = (e) => {
    e.preventDefault();
    setTasks([...tasks, { id: Date.now(), title: draft, done: false }]);
    setDraft("");
  };
  const toggle = (id) => setTasks(tasks.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));
  return (
    <main className="app">
      <header className="head">
        <h1>Tasks</h1>
        <p className="count">{tasks.filter((t) => t.done).length} of {tasks.length} done</p>
      </header>
      <form className="add" onSubmit={add}>
        <input type="text" placeholder="A new task" value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button>Add</button>
      </form>
      {tasks.length === 0 ? (
        <p className="empty">Nothing to do.</p>
      ) : (
        <ul className="tasks">
          {tasks.map((t) => <TaskRow key={t.id} task={t} onToggle={toggle} />)}
        </ul>
      )}
    </main>
  );
}
// endregion
