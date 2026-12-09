import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import App from "./App";
import "./index.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <PageErrorBoundary>
      <App />
    </PageErrorBoundary>
  </StrictMode>,
);
