import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import QRCode from "qrcode";
import { LiveRenderer } from "./renderer";
import type { Comment, Monitor, Settings, Snapshot } from "./types";
import "./style.css";

const defaults: Settings = {
  server_url: "https://nico-slide.xpa.dev",
  session_id: "",
  local: false,
  port: 3000,
  monitor: "",
  scale: 1,
  opacity: 1,
  qr_visible: true,
  qr_corner: "bottom-right",
  display_mode: "comments",
};
const empty: Snapshot = {
  settings: defaults,
  connection: {
    connected: false,
    accepting: false,
    participant_url: "",
    message: "",
  },
  visible: false,
  shortcut_available: true,
};
function useQr(url: string) {
  const [image, setImage] = useState("");
  useEffect(() => {
    let alive = true;
    setImage("");
    if (url)
      QRCode.toDataURL(url, {
        width: 800,
        margin: 4,
        errorCorrectionLevel: "M",
      })
        .then((v) => {
          if (alive) setImage(v);
        })
        .catch(() => {});
    return () => {
      alive = false;
    };
  }, [url]);
  return image;
}
function useSnapshot() {
  const [state, setState] = useState<Snapshot>(empty);
  useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    const unlisten = listen<Snapshot>("state", (e) => {
      if (alive) setState(e.payload);
    });
    void unlisten
      .then(() => invoke<Snapshot>("snapshot"))
      .then((s) => {
        if (alive) setState(s);
      });
    return () => {
      alive = false;
      void unlisten.then((fn) => fn());
    };
  }, []);
  return state;
}
function Overlay() {
  const state = useSnapshot();
  const s = state.settings;
  const canvas = useRef<HTMLCanvasElement>(null);
  const latest = useRef(state);
  latest.current = state;
  const qr = useQr(state.connection.participant_url);
  useEffect(() => {
    if (!canvas.current) return;
    if (!isTauri()) return;
    const surface = canvas.current;
    const size = () => ({
      width: Math.max(1, Math.round(innerWidth * devicePixelRatio)),
      height: Math.max(1, Math.round(innerHeight * devicePixelRatio)),
    });
    const initial = size();
    surface.width = initial.width;
    surface.height = initial.height;
    const renderer = new LiveRenderer(surface, s.scale);
    const resize = () => {
      const { width, height } = size();
      renderer.resize(width, height);
    };
    window.addEventListener("resize", resize);
    // Moving the overlay between monitors with the same CSS size but a different
    // scale factor (e.g. 1920x1080@1.0 -> 3840x2160@2.0) fires no "resize"
    // event, so the backing store would stay at the old density.
    let dprQuery: MediaQueryList | undefined;
    const watchDpr = () => {
      dprQuery?.removeEventListener("change", onDprChange);
      dprQuery = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
      dprQuery.addEventListener("change", onDprChange);
    };
    const onDprChange = () => {
      resize();
      watchDpr();
    };
    watchDpr();
    const events = [
      listen<Comment>("comment", (e) => {
        if (
          latest.current.visible &&
          latest.current.settings.display_mode === "comments"
        )
          renderer.add(e.payload);
      }),
      listen("clear", () => renderer.clear()),
    ];
    return () => {
      window.removeEventListener("resize", resize);
      dprQuery?.removeEventListener("change", onDprChange);
      void Promise.all(events).then((fns) => fns.forEach((fn) => fn()));
      renderer.destroy();
    };
  }, [s.scale]);
  useEffect(() => {
    document.documentElement.classList.add("overlay-root");
    const report = (event: ErrorEvent) => {
      void emit(
        "display-error",
        `コメント描画に失敗しました: ${event.message}`,
      );
    };
    window.addEventListener("error", report);
    return () => window.removeEventListener("error", report);
  }, []);
  const showQr = s.qr_visible && !!qr && state.connection.connected;
  const join = s.display_mode === "join";
  return (
    <div className={`overlay ${join ? "join" : ""}`}>
      <canvas
        ref={canvas}
        width={1920}
        height={1080}
        style={{ opacity: s.opacity, display: join ? "none" : "block" }}
      />
      {join ? (
        <div className="join-content">
          <h1>コメントはこちらから</h1>
          {showQr && <img src={qr} alt="コメント投稿用QRコード" />}
          <p>
            {state.connection.connected
              ? showQr
                ? "スマートフォンでQRコードを読み取ってください"
                : "こちらのURLからコメントを送れます"
              : "サーバーに接続しています…"}
          </p>
          {state.connection.connected && (
            <small>{state.connection.participant_url}</small>
          )}
        </div>
      ) : (
        showQr && (
          <div className={`corner-qr ${s.qr_corner}`}>
            <img src={qr} alt="コメント投稿用QRコード" />
            <span>コメントを送る</span>
          </div>
        )
      )}
    </div>
  );
}
let autoConnected = false;
function Manager() {
  const state = useSnapshot();
  const s = state.settings;
  const [screens, setScreens] = useState<Monitor[]>([]);
  const [server, setServer] = useState(defaults.server_url);
  const [sessionId, setSessionId] = useState("");
  const [managementToken, setManagementToken] = useState("");
  const [access, setAccess] = useState<{ id: string; token: string } | null>(
    null,
  );
  const [port, setPort] = useState(3000);
  const [local, setLocal] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const qr = useQr(state.connection.participant_url);
  async function action(command: string, args?: Record<string, unknown>) {
    setError("");
    try {
      return await invoke(command, args);
    } catch (e) {
      setError(String(e));
    }
  }
  async function save(patch: Partial<Settings>) {
    await action("save_settings", { settings: { ...s, ...patch } });
  }
  useEffect(() => {
    if (!isTauri()) {
      setError("デスクトップアプリから起動してください。");
      return;
    }
    void invoke<Snapshot>("snapshot").then((v) => {
      setServer(v.settings.server_url);
      setSessionId(v.settings.session_id);
      setPort(v.settings.port);
      setLocal(v.settings.local);
      if (!autoConnected) {
        autoConnected = true;
        setBusy(true);
        void action("connect_server").finally(() => setBusy(false));
      }
    });
    const refresh = () => {
      void invoke<Monitor[]>("monitors")
        .then(setScreens)
        .catch((e) => setError(String(e)));
    };
    refresh();
    const timer = setInterval(refresh, 3000);
    const unlisten = listen<string>("display-error", (e) =>
      setError(e.payload),
    );
    return () => {
      clearInterval(timer);
      void unlisten.then((fn) => fn());
    };
  }, []);
  async function connect() {
    if (managementToken.trim() && (!sessionId.trim() || local)) {
      setError(
        "既存セッションへの参加にはセッションIDと外部サーバーURLを指定してください。",
      );
      return;
    }
    setBusy(true);
    setError("");
    setAccess(null);
    try {
      await invoke("save_settings", {
        settings: {
          ...s,
          server_url: server,
          session_id: sessionId.trim(),
          local,
          port,
        },
      });
      await invoke("connect_server", {
        managementToken: managementToken.trim() || null,
      });
      setManagementToken("");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function display(mode: Settings["display_mode"]) {
    if (!s.monitor) {
      setError("表示先の画面を選択してください。");
      return;
    }
    setError("");
    try {
      await invoke("save_settings", { settings: { ...s, display_mode: mode } });
      await invoke("set_visible", { enabled: true });
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <main className="manager">
      <section className="status-row">
        <span className={state.connection.connected ? "dot online" : "dot"} />
        <span>
          {busy
            ? "セッションを作成しています…"
            : state.connection.message || "未接続"}
        </span>
        <span className="status-label">
          {state.connection.accepting ? "受付中" : "受付停止中"}
        </span>
      </section>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <section>
        <h2>表示</h2>
        <label className="field">
          表示先
          <select
            value={s.monitor}
            onChange={(e) => void save({ monitor: e.target.value })}
          >
            <option value="">画面を選択</option>
            {screens.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name} — {m.width} × {m.height}
              </option>
            ))}
          </select>
        </label>
        <div className="buttons">
          <button
            className={
              state.visible && s.display_mode === "comments" ? "selected" : ""
            }
            onClick={() => void display("comments")}
          >
            コメント表示
          </button>
          <button
            className={
              state.visible && s.display_mode === "join" ? "selected" : ""
            }
            onClick={() => void display("join")}
          >
            参加案内を全画面表示
          </button>
          <button
            disabled={!state.visible}
            onClick={() => void action("set_visible", { enabled: false })}
          >
            非表示
          </button>
        </div>
        <div className="controls">
          <label>
            文字サイズ{" "}
            <input
              aria-label="文字サイズ"
              type="range"
              min="0.5"
              max="2"
              step="0.1"
              value={s.scale}
              onChange={(e) => void save({ scale: +e.target.value })}
            />
            <output>{s.scale.toFixed(1)}倍</output>
          </label>
          <label>
            不透明度{" "}
            <input
              aria-label="不透明度"
              type="range"
              min="0.2"
              max="1"
              step="0.05"
              value={s.opacity}
              onChange={(e) => void save({ opacity: +e.target.value })}
            />
            <output>{Math.round(s.opacity * 100)}%</output>
          </label>
        </div>
        <div className="buttons">
          <button
            disabled={!state.connection.connected || busy}
            className="primary"
            onClick={() =>
              void action("set_accepting", {
                accepting: !state.connection.accepting,
              })
            }
          >
            {state.connection.accepting ? "受付を停止" : "受付を開始"}
          </button>
          <button
            disabled={!state.visible || s.display_mode !== "comments"}
            onClick={() => void action("test_comment")}
          >
            テスト投稿
          </button>
          <button onClick={() => void action("clear_comments")}>
            コメントを消去
          </button>
        </div>
      </section>
      <section>
        <h2>参加用QRコード</h2>
        <div className="qr-settings">
          <div className="qr-preview">
            {qr ? (
              <img src={qr} alt="参加用QRコード" />
            ) : (
              <span>接続後に表示</span>
            )}
          </div>
          <div className="qr-controls">
            <label className="check">
              <input
                type="checkbox"
                checked={s.qr_visible}
                onChange={(e) => void save({ qr_visible: e.target.checked })}
              />
              投影画面にQRコードを表示
            </label>
            <label className="field">
              表示位置
              <select
                value={s.qr_corner}
                onChange={(e) => void save({ qr_corner: e.target.value })}
              >
                <option value="bottom-right">右下</option>
                <option value="bottom-left">左下</option>
                <option value="top-right">右上</option>
                <option value="top-left">左上</option>
              </select>
            </label>
            <div className="url-row">
              <input
                aria-label="参加用URL"
                readOnly
                value={state.connection.participant_url}
                placeholder="接続後にURLが発行されます"
              />
              <button
                disabled={!state.connection.participant_url}
                onClick={() => {
                  void navigator.clipboard
                    .writeText(state.connection.participant_url)
                    .then(() => {
                      setCopied(true);
                      setTimeout(() => setCopied(false), 2000);
                    })
                    .catch(() =>
                      setError(
                        "コピーできませんでした。URLを選択してコピーしてください。",
                      ),
                    );
                }}
              >
                {copied ? "コピー済み" : "コピー"}
              </button>
            </div>
          </div>
        </div>
      </section>
      <details>
        <summary>接続設定</summary>
        <label className="field">
          セッションID（任意）
          <input
            value={sessionId}
            maxLength={64}
            onChange={(e) => setSessionId(e.target.value)}
            placeholder="空欄で自動生成"
            autoCapitalize="none"
            spellCheck={false}
          />
        </label>
        <p className="note">
          半角英数字・ハイフン・アンダースコア、最大64文字。既存セッションへの参加には管理キーも必要です。
        </p>
        <label className="field">
          管理キー（既存セッションに参加する場合）
          <input
            type="password"
            value={managementToken}
            onChange={(e) => setManagementToken(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        <label className="field">
          サーバーURL
          <input
            type="url"
            value={server}
            onChange={(e) => setServer(e.target.value)}
            placeholder={
              local ? "ローカル利用のみなら空欄" : "https://nico-slide.xpa.dev"
            }
          />
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={local}
            onChange={(e) => {
              setLocal(e.target.checked);
              if (e.target.checked) setServer("");
              else setServer(defaults.server_url);
            }}
          />
          このPCでサーバーを起動
        </label>
        {local && (
          <label className="field">
            ポート
            <input
              type="number"
              min="1"
              max="65535"
              value={port}
              onChange={(e) => setPort(+e.target.value)}
            />
          </label>
        )}
        <button disabled={busy} onClick={() => void connect()}>
          {managementToken.trim()
            ? "既存セッションに参加"
            : "新しいセッションを作成"}
        </button>
        <button
          disabled={busy || !state.connection.connected}
          onClick={async () => {
            if (access) {
              setAccess(null);
              return;
            }
            const value = await action("session_access");
            if (value) setAccess(value as { id: string; token: string });
          }}
        >
          {access ? "管理キーを隠す" : "他の表示アプリ用の管理キーを表示"}
        </button>
        {access && (
          <div>
            <label className="field">
              接続中のセッションID
              <input readOnly value={access.id} />
            </label>
            <label className="field">
              共有する管理キー
              <input readOnly value={access.token} autoComplete="off" />
            </label>
            <p className="note">
              表示アプリの管理者だけに共有してください。このキーでコメントの受信と受付操作ができます。参加者には参加URLだけを共有してください。
            </p>
          </div>
        )}
        <p className="note">
          同じIDと管理キーで表示アプリを追加できます。受付の開始・停止は全アプリ共通です。管理キーは保存しません。接続が切れた場合は、同じセッションへ自動で再接続します。
        </p>
      </details>
      <p className="note">
        {state.shortcut_available
          ? "表示切替: Ctrl+Shift+Space（Macは⌘+Shift+Space）。"
          : "表示切替キーを登録できませんでした。トレイ／メニューバーから操作してください。"}
        <br />
        投影画面はマウス・キー操作を妨げません。この画面を閉じても動作を続けます。終了はトレイ／メニューバーから行えます。
      </p>
    </main>
  );
}
createRoot(document.getElementById("root")!).render(
  location.search.includes("overlay") ? <Overlay /> : <Manager />,
);
