import "./host.ts";
import "./theme.ts";
import { render } from "solid-js/web";
import { App } from "./App.tsx";
import "./styles.css";
import "./workspace.css";
import "./components/taskSpace.css";

render(() => <App />, document.getElementById("root")!);
