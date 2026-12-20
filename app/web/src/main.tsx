import { createRoot } from "react-dom/client";
import App from "./App";
import { connect } from "./session";

createRoot(document.getElementById("root")!).render(<App connect={connect} />);
