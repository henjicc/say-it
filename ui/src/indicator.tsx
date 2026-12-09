import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { IndicatorApp } from "./indicator/IndicatorApp";
import "./indicator/indicator.css";

createRoot(document.getElementById("indicator-root")!).render(
  <StrictMode>
    <PageErrorBoundary>
      <IndicatorApp />
    </PageErrorBoundary>
  </StrictMode>,
);
