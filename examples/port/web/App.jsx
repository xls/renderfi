// The web app that examples/port is a port of. It is not built here: it is
// the input of the port (see .claude/skills/port-web-app).

// region: web
import { useEffect, useState } from "react";
import "./app.css";

function TaskItem({ task, onToggle, onRemove }) {
  return (
    <li className={task.done ? "task done" : "task"}>
      <label>
        <input type="checkbox" checked={task.done} onChange={() => onToggle(task.id)} />
        <span className="title">{task.title}</span>
      </label>
      <button className="remove" aria-label="Remove" onClick={() => onRemove(task.id)}>×</button>
    </li>
  );
}

export default function App() {
  const [tasks, setTasks] = useState(() => JSON.parse(localStorage.getItem("tasks") ?? "[]"));
  const [draft, setDraft] = useState("");
  useEffect(() => localStorage.setItem("tasks", JSON.stringify(tasks)), [tasks]);

  const add = (e) => {
    e.preventDefault();
    if (!draft.trim()) return;
    setTasks([...tasks, { id: Date.now(), title: draft.trim(), done: false }]);
    setDraft("");
  };
  const toggle = (id) => setTasks(tasks.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));
  const remove = (id) => setTasks(tasks.filter((t) => t.id !== id));

  return (
    <div className="app">
      <h1>Tasks</h1>
      <form className="add" onSubmit={add}>
        <input type="text" placeholder="A new task" value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button>Add</button>
      </form>
      <ul className="tasks">
        {tasks.map((t) => (
          <TaskItem key={t.id} task={t} onToggle={toggle} onRemove={remove} />
        ))}
      </ul>
      <p className="count">{tasks.filter((t) => t.done).length} of {tasks.length} done</p>
    </div>
  );
}
// endregion
