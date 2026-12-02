// The only way the UI talks to the core. Commands are allowlisted in
// src-tauri/capabilities/main.json. Nothing here ever carries a token.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface Status {
  claude_connections: number;
  last_call_ms: number | null;
  socket_path: string | null;
  socket_error: string | null;
  sidecar_path: string;
  sidecar_found: boolean;
  config_snippet: string;
}

export const getStatus = (): Promise<Status> => invoke<Status>("get_status");

export const onStatus = (cb: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status-changed", (e) => cb(e.payload));

/** True when running inside the Tauri webview rather than a plain browser. */
export const inTauri = (): boolean => "__TAURI_INTERNALS__" in window;
