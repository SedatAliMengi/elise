// Theme first, so the phone's own stylesheet (last) can override it.
import "../../src/styles/theme.css";
import "../../src/styles/nihil.css";
import "../../src/calendar/calendar.css"; // the event editor's looks
import "@fontsource/outfit/latin-300.css";
import "@fontsource/outfit/latin-400.css";
import "@fontsource/outfit/latin-500.css";
import "@fontsource/outfit/latin-600.css";
import "@fontsource/outfit/latin-ext-400.css"; // ş, ğ, ı
import "@fontsource/outfit/latin-ext-500.css";
import "@fontsource/cormorant-garamond/latin-600.css";
import "@fontsource/cormorant-garamond/latin-500-italic.css";
import "./phone.css";
import ReactDOM from "react-dom/client";
import ErrorBoundary from "../../src/components/ErrorBoundary";
import { initMode } from "../../src/lib/mode";
import PhoneApp from "./PhoneApp";

initMode();
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ErrorBoundary>
    <PhoneApp />
  </ErrorBoundary>,
);
