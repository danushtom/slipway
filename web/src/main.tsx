import "./styles.css";
import { QueryCache, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { ApiError } from "./api";
import { App } from "./App";
import { ErrorBoundary } from "./ErrorBoundary";
import { Toaster } from "./components/ui/sonner";

const client: QueryClient = new QueryClient({
  queryCache: new QueryCache({
    // An expired session shows the sign-in page, whichever request noticed it first.
    onError: (error) => {
      if (error instanceof ApiError && error.status === 401) client.setQueryData(["me"], null);
    },
  }),
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      retry: (count, error) => count < 2 && !(error instanceof ApiError && error.status >= 400),
    },
  },
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={client}>
      <BrowserRouter>
        <ErrorBoundary>
          <App />
        </ErrorBoundary>
      </BrowserRouter>
      <Toaster theme="light" position="bottom-right" />
    </QueryClientProvider>
  </StrictMode>,
);
