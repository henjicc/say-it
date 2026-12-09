import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { ContextDebugApp } from "@/context-debug/ContextDebugApp";
import "@/index.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <PageErrorBoundary>
      <ContextDebugApp />
    </PageErrorBoundary>
  </StrictMode>,
);
