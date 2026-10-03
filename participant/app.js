const $ = (id) => document.getElementById(id);
const session = location.pathname.match(/^\/s\/([A-Za-z0-9_-]{1,64})\/?$/)?.[1];
const base = `/api/sessions/${session}`;
let color = "white",
  accepting = false,
  sending = false;
const names = ["白", "赤", "ピンク", "オレンジ", "黄色", "緑", "水色", "紫"];
["white", "red", "pink", "orange", "yellow", "green", "cyan", "purple"].forEach(
  (value, index) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "swatch";
    b.dataset.color = value;
    b.setAttribute("aria-label", names[index]);
    b.setAttribute("aria-pressed", String(value === color));
    b.onclick = () => {
      color = value;
      for (const el of $("colors").children)
        el.setAttribute("aria-pressed", String(el === b));
    };
    $("colors").appendChild(b);
  },
);
function update() {
  const length = [...$("text").value.trim()].length;
  $("counter").textContent = `${length} / 100`;
  $("send").disabled = !accepting || sending || length < 1 || length > 100;
}
$("text").addEventListener("input", update);
async function poll() {
  try {
    const r = await fetch(`${base}/status`);
    if (!r.ok)
      throw new Error(r.status === 404 ? "セッション終了" : "接続できません");
    const data = await r.json();
    accepting = data.accepting;
    $("status").textContent = accepting ? "● コメント受付中" : "受付待ち";
  } catch (e) {
    accepting = false;
    $("status").textContent = e.message || "再接続中";
  }
  update();
  setTimeout(poll, 3000);
}
$("comment-form").onsubmit = async (e) => {
  e.preventDefault();
  if (!accepting || sending) return;
  sending = true;
  update();
  $("message").textContent = "";
  try {
    const r = await fetch(`${base}/comments`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        text: $("text").value,
        color,
        size: $("size").value,
        position: $("position").value,
      }),
    });
    const data = await r.json().catch(() => ({}));
    if (!r.ok)
      throw new Error(
        data.error || "送信できませんでした。入力を確認してください。",
      );
    $("text").value = "";
    $("message").textContent = "送信しました！";
  } catch (e) {
    $("message").textContent =
      e.message || "接続を確認して、もう一度送信してください。";
  } finally {
    sending = false;
    update();
  }
};
if (session) poll();
else $("status").textContent = "QRコードを読み直してください";
