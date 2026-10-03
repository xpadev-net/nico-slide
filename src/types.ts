export interface Settings {
  server_url: string;
  session_id: string;
  local: boolean;
  port: number;
  monitor: string;
  scale: number;
  opacity: number;
  qr_visible: boolean;
  qr_corner: string;
  display_mode: "comments" | "join";
}
export interface Snapshot {
  settings: Settings;
  connection: {
    connected: boolean;
    accepting: boolean;
    participant_url: string;
    message: string;
  };
  visible: boolean;
  shortcut_available: boolean;
}
export interface Monitor {
  id: string;
  name: string;
  width: number;
  height: number;
  scale: number;
}
export interface Comment {
  id: string;
  text: string;
  color: string;
  size: string;
  position: string;
}
