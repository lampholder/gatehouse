// The only way the UI talks to the core. Commands are allowlisted in
// src-tauri/capabilities/main.json. Nothing here ever carries a token.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type GoogleStatus =
  | { state: "not_configured" }
  | { state: "signed_out" }
  | { state: "signing_in" }
  | { state: "signed_in"; email: string; name: string }
  | { state: "needs_sign_in"; email: string };

export interface Status {
  claude_connections: number;
  last_call_ms: number | null;
  socket_path: string | null;
  socket_error: string | null;
  google: GoogleStatus;
  google_error: string | null;
  sidecar_path: string;
  sidecar_found: boolean;
  config_snippet: string;
}

export const getStatus = (): Promise<Status> => invoke<Status>("get_status");

export const onStatus = (cb: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status-changed", (e) => cb(e.payload));

/** Opens Google's sign-in page in the browser. Progress arrives as status. */
export const signIn = (): Promise<void> => invoke("sign_in");
export const cancelSignIn = (): Promise<void> => invoke("cancel_sign_in");
export const signOut = (): Promise<void> => invoke("sign_out");

export type Listing =
  | { kind: "shared_drives" }
  | { kind: "my_drive" }
  | { kind: "shared_with_me" }
  | { kind: "folder"; folder_id: string; drive_id: string | null };

export interface BrowseItem {
  id: string;
  name: string;
  kind: "drive" | "folder" | "file" | "shortcut";
  mime_type: string;
  modified_time: string | null;
  size: number | null;
  drive_id: string | null;
  /** The folder to list when expanded; null if it can't be expanded. */
  children_of: string | null;
}

export interface BrowsePage {
  items: BrowseItem[];
  next_page_token: string | null;
}

export const browse = (listing: Listing, pageToken: string | null): Promise<BrowsePage> =>
  invoke<BrowsePage>("browse", { listing, pageToken });

/** True when running inside the Tauri webview rather than a plain browser. */
export const inTauri = (): boolean => "__TAURI_INTERNALS__" in window;
