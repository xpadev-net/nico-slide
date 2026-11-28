import { test, expect } from "@playwright/test";
import { createRequire } from "node:module";
const NativeWebSocket = createRequire(import.meta.url)(
  "../node_modules/playwright-core/lib/utilsBundle.js",
).ws;

test("mobile participant page is simple, rejects a closed session and handles Unicode", async ({
  page,
  request,
}) => {
  const response = await request.post("http://127.0.0.1:3000/api/sessions");
  const session = await response.json();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(session.participant_url);
  await expect(page.getByRole("heading")).toHaveText("コメントを送る");
  await expect(page.getByText("NICO SLIDE")).toHaveCount(0);
  await expect(page.locator("#status")).toHaveText("受付待ち");
  await page.locator("#text").fill("🎉".repeat(100));
  await expect(page.locator("#counter")).toHaveText("100 / 100");
  await expect(
    page.getByRole("button", { name: "送信", exact: true }),
  ).toBeDisabled();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  await page.screenshot({ path: "artifacts/participant.png", fullPage: true });
});

test("overlay renders real niconicomments and clears", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/?overlay");
  await page.evaluate(async () => {
    const { LiveRenderer } = await import("/src/renderer.ts");
    const canvas = document.querySelector("canvas")!;
    const renderer = new LiveRenderer(canvas, 1);
    (window as any).testRenderer = renderer;
    renderer.add({
      id: "test",
      text: "発表おつかれさまです！🎉",
      color: "white",
      size: "big",
      position: "top",
    });
  });
  await expect
    .poll(() =>
      page
        .locator("canvas")
        .evaluate((c) =>
          Array.from(
            (c as HTMLCanvasElement)
              .getContext("2d")!
              .getImageData(0, 0, 1920, 1080).data,
          ).some((v, i) => i % 4 === 3 && v > 0),
        ),
    )
    .toBe(true);
  await page.screenshot({ path: "artifacts/comment-overlay.png" });
  await page.evaluate(() => (window as any).testRenderer.clear());
  expect(
    await page
      .locator("canvas")
      .evaluate((c) =>
        Array.from(
          (c as HTMLCanvasElement)
            .getContext("2d")!
            .getImageData(0, 0, 1920, 1080).data,
        ).some((v, i) => i % 4 === 3 && v > 0),
      ),
  ).toBe(false);
  // Native window routing is tested separately; this checks the real canvas renderer.
  expect(errors.filter((e) => !e.includes("__TAURI_INTERNALS__"))).toEqual([]);
});

test("renderer survives one simulated hour with bounded retained comments", async ({
  page,
}) => {
  test.setTimeout(60000);
  await page.goto("/?overlay");
  const result = await page.evaluate(async () => {
    const { LiveRenderer } = await import("/src/renderer.ts");
    // Integer milliseconds avoid floating-point cancellation at the 10s boundary.
    let time = 0;
    Object.defineProperty(performance, "now", {
      configurable: true,
      value: () => time,
    });
    // Drive frames explicitly: simulate lifetime/rotation, not wall-clock performance.
    window.requestAnimationFrame = () => 1;
    window.cancelAnimationFrame = () => {};
    const renderer = new LiveRenderer(document.querySelector("canvas")!, 1);
    let peakRetained = 0,
      peakTimeline = 0;
    for (let second = 0; second < 3600; second++) {
      time += 1000;
      renderer.add({
        id: String(second),
        text: `テスト ${second} 🎉`,
        color: "white",
        size: "medium",
        position: "flow",
      });
      (renderer as any).draw();
      peakRetained = Math.max(peakRetained, (renderer as any).recent.length);
      peakTimeline = Math.max(
        peakTimeline,
        (renderer as any).renderer.comments.length,
      );
    }
    renderer.clear();
    renderer.add({
      id: "last",
      text: "終了後も描画できます",
      color: "cyan",
      size: "big",
      position: "top",
    });
    // Fixed comments start 180 vpos (1.8 seconds) after receipt.
    // The simulated clock must reach their scheduled start before checking pixels.
    time += 1800;
    (renderer as any).draw();
    const pixels = document
      .querySelector("canvas")!
      .getContext("2d")!
      .getImageData(0, 0, 1920, 1080).data;
    const visible = pixels.some((v, i) => i % 4 === 3 && v > 0);
    renderer.destroy();
    return { peakRetained, peakTimeline, visible };
  });
  expect(result.peakRetained).toBeLessThanOrEqual(10);
  expect(result.peakTimeline).toBeLessThanOrEqual(71);
  expect(result.visible).toBe(true);
});

test("QR corner, full-screen invitation and QR off switch", async ({
  page,
}) => {
  await page.goto("/tests/harness.html?overlay");
  for (const corner of [
    "bottom-right",
    "bottom-left",
    "top-right",
    "top-left",
  ]) {
    await page.evaluate(
      (qr_corner) => (window as any).updateFixture({ qr_corner }),
      corner,
    );
    const qr = page.locator(`.corner-qr.${corner}`);
    await expect(qr.locator("img")).toBeVisible();
    const box = (await qr.boundingBox())!;
    const viewport = page.viewportSize()!;
    expect(
      corner.endsWith("left") ? box.x : viewport.width - box.x - box.width,
    ).toBeCloseTo(24);
    expect(
      corner.startsWith("top") ? box.y : viewport.height - box.y - box.height,
    ).toBeCloseTo(24);
  }
  await page.evaluate(() =>
    (window as any).updateFixture({ display_mode: "join" }),
  );
  await expect(
    page.getByRole("heading", { name: "コメントはこちらから" }),
  ).toBeVisible();
  await expect(page.locator(".join-content img")).toBeVisible();
  await page.screenshot({ path: "artifacts/join-screen.png" });
  await page.evaluate(() =>
    (window as any).updateFixture({ qr_visible: false }),
  );
  await expect(page.locator(".join-content img")).toHaveCount(0);
  await expect(
    page.getByText("こちらのURLからコメントを送れます"),
  ).toBeVisible();
  await page.evaluate(() =>
    (window as any).updateFixture({
      qr_visible: true,
      display_mode: "comments",
      qr_corner: "top-left",
    }),
  );
  await expect(page.locator(".corner-qr.top-left img")).toBeVisible();
});

test("minimal management controls and QR visibility setting", async ({
  page,
}) => {
  await page.goto("/tests/harness.html");
  await expect(page.getByText("接続済み", { exact: true })).toBeVisible();
  await page
    .getByRole("checkbox", { name: "投影画面にQRコードを表示" })
    .uncheck();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).fixture.settings.qr_visible),
    )
    .toBe(false);
  await page.getByRole("button", { name: "参加案内を全画面表示" }).click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).fixture.settings.display_mode),
    )
    .toBe("join");
  await page.getByRole("button", { name: "受付を開始" }).click();
  await expect(page.getByRole("button", { name: "受付を停止" })).toBeVisible();
  await page.screenshot({ path: "artifacts/manager.png", fullPage: true });
});

test("management saves a custom session ID and can return to automatic IDs", async ({
  page,
}) => {
  await page.goto("/tests/harness.html");
  await page.getByText("接続設定", { exact: true }).click();
  const id = page.getByRole("textbox", { name: "セッションID（任意）" });
  await expect(id).toHaveValue("");
  await id.fill(" conference-2026 ");
  await page.getByRole("button", { name: "新しいセッションを作成" }).click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).fixture.settings.session_id),
    )
    .toBe("conference-2026");
  await id.fill("");
  await page.getByRole("button", { name: "新しいセッションを作成" }).click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).fixture.settings.session_id),
    )
    .toBe("");
});

test("invalid join settings preserve the active presenter and saved settings", async ({
  page,
}) => {
  await page.goto("/tests/harness.html");
  await page.getByRole("button", { name: "受付を開始", exact: true }).click();
  await page.getByText("接続設定", { exact: true }).click();
  await page
    .getByLabel("管理キー（既存セッションに参加する場合）", { exact: true })
    .fill("key");
  for (const local of [false, true]) {
    if (local) {
      await page
        .getByLabel("セッションID（任意）", { exact: true })
        .fill("conference");
      await page.getByLabel("このPCでサーバーを起動").check();
    }
    await page
      .getByRole("button", { name: "既存セッションに参加", exact: true })
      .click();
    await expect(
      page.getByText(
        "既存セッションへの参加にはセッションIDと外部サーバーURLを指定してください。",
        { exact: true },
      ),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "受付を停止", exact: true }),
    ).toBeEnabled();
    expect(
      await page.evaluate(() => ({
        connected: (window as any).fixture.connection.connected,
        local: (window as any).fixture.settings.local,
        id: (window as any).fixture.settings.session_id,
        token: (window as any).lastConnect?.managementToken ?? null,
      })),
    ).toEqual({ connected: true, local: false, id: "", token: null });
  }
});

test("management keys are passed only to connection and never saved in settings", async ({
  page,
}) => {
  await page.goto("/tests/harness.html");
  await page.getByText("接続設定", { exact: true }).click();
  await page
    .getByRole("button", { name: "他の表示アプリ用の管理キーを表示" })
    .click();
  await expect(
    page.getByLabel("共有する管理キー", { exact: true }),
  ).toHaveValue("fixture-management-key");
  await page.getByRole("button", { name: "管理キーを隠す" }).click();
  await expect(
    page.getByLabel("共有する管理キー", { exact: true }),
  ).toHaveCount(0);
  await page
    .getByLabel("セッションID（任意）", { exact: true })
    .fill("shared-session");
  const key = page.getByLabel("管理キー（既存セッションに参加する場合）", {
    exact: true,
  });
  await key.fill("fixture-management-key");
  await expect(key).toHaveAttribute("type", "password");
  await page
    .getByRole("button", { name: "既存セッションに参加", exact: true })
    .click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).lastConnect.managementToken),
    )
    .toBe("fixture-management-key");
  await expect(key).toHaveValue("");
  expect(
    await page.evaluate(() => JSON.stringify((window as any).fixture)),
  ).not.toContain("fixture-management-key");
});

test("overlay keeps rendering when animation frames are suspended", async ({
  page,
}) => {
  await page.addInitScript(() => {
    window.requestAnimationFrame = () => 1;
  });
  await page.goto("/tests/harness.html?overlay");
  await expect(page.getByAltText("コメント投稿用QRコード")).toBeVisible();
  await page.evaluate(() =>
    (window as any).emitFixture("comment", {
      id: "paused-frame-test",
      text: "テストコメントです 🎉",
      color: "white",
      size: "medium",
      position: "flow",
    }),
  );
  await expect
    .poll(
      () =>
        page.locator("canvas").evaluate((c) => {
          const canvas = c as HTMLCanvasElement;
          return canvas
            .getContext("2d")!
            .getImageData(0, 0, canvas.width, canvas.height)
            .data.some((v, i) => i % 4 === 3 && v > 0);
        }),
      // Allow the 1.8-second scheduled start plus the 100ms fallback timer
      // and polling overhead, including on slower CI workers.
      { timeout: 5000, intervals: [100] },
    )
    .toBe(true);
});

test("hidden comments are discarded instead of replayed after showing", async ({
  page,
}) => {
  await page.goto("/tests/harness.html?overlay");
  await expect(page.getByAltText("コメント投稿用QRコード")).toBeVisible();
  await page.evaluate(async () => {
    (window as any).fixture.visible = false;
    await (window as any).emitFixture("state", (window as any).fixture);
  });
  await page.waitForTimeout(50);
  await page.evaluate(async () => {
    await (window as any).emitFixture("comment", {
      id: "hidden",
      text: "表示しないコメント",
      color: "white",
      size: "big",
      position: "top",
    });
    (window as any).fixture.visible = true;
    await (window as any).emitFixture("state", (window as any).fixture);
  });
  // Check after the scheduled start so an accidentally queued comment cannot
  // pass merely because its 1.8-second display delay has not elapsed yet.
  await page.waitForTimeout(2100);
  expect(
    await page.locator("canvas").evaluate((c) => {
      const canvas = c as HTMLCanvasElement;
      return canvas
        .getContext("2d")!
        .getImageData(0, 0, canvas.width, canvas.height)
        .data.some((v, i) => i % 4 === 3 && v > 0);
    }),
  ).toBe(false);
});

test("participant posts using a separate public URL for a custom session", async ({
  page,
  request,
}) => {
  const response = await request.post("http://127.0.0.1:3000/api/sessions", {
    data: { id: "Conference-2026_" + Date.now() },
  });
  expect(response.status()).toBe(201);
  const session = await response.json();
  expect(new URL(session.participant_url).pathname).not.toBe(
    `/s/${session.id}`,
  );
  const ws = new NativeWebSocket(
    `ws://127.0.0.1:3000/api/sessions/${session.id}/presenter`,
    { headers: { Authorization: `Bearer ${session.token}` } },
  );
  try {
    await new Promise<void>((resolve, reject) => {
      ws.once("open", resolve);
      ws.once("error", reject);
    });
    await new Promise<void>((resolve) => {
      ws.on("message", (raw) => {
        const event = JSON.parse(String(raw));
        if (event.type === "status" && event.accepting) resolve();
      });
      ws.send(JSON.stringify({ type: "set_accepting", accepting: true }));
    });
    await page.goto(session.participant_url);
    await expect(page.locator("#status")).toHaveText("● コメント受付中");
    const received = new Promise<any>((resolve) => {
      ws.on("message", (raw) => {
        const event = JSON.parse(String(raw));
        if (event.type === "comment") resolve(event.comment);
      });
    });
    await page.locator("#text").fill("共有プレゼンに参加 🎉");
    await page.getByRole("button", { name: "送信", exact: true }).click();
    await expect(page.getByRole("status")).toHaveText("送信しました！");
    expect((await received).text).toBe("共有プレゼンに参加 🎉");
  } finally {
    ws.close();
  }
});

test("clearing a Retina canvas does not accumulate drawing scale", async ({
  page,
}) => {
  await page.goto("/?overlay");
  const result = await page.evaluate(async () => {
    const { LiveRenderer } = await import("/src/renderer.ts");
    const canvas = document.querySelector("canvas")!;
    canvas.width = 2880;
    canvas.height = 1800;
    const renderer = new LiveRenderer(canvas, 1);
    const context = canvas.getContext("2d")!;
    const initial = context.getTransform();
    for (let i = 0; i < 20; i++) renderer.clear();
    const after = context.getTransform();
    renderer.destroy();
    return { initial: [initial.a, initial.d], after: [after.a, after.d] };
  });
  expect(result.after).toEqual(result.initial);
});

test("renderer supports non-16:9 canvases and in-place resize", async ({
  page,
}) => {
  await page.goto("/?overlay");
  await page.evaluate(async () => {
    const { LiveRenderer } = await import("/src/renderer.ts");
    const canvas = document.querySelector("canvas")!;
    canvas.width = 2560;
    canvas.height = 1080; // 21:9, wider than the 1920x1080 stage
    const renderer = new LiveRenderer(canvas, 1);
    (window as any).wideRenderer = renderer;
    renderer.add({
      id: "wide",
      text: "ultrawide",
      color: "white",
      size: "big",
      position: "top",
    });
  });
  const drawn = () =>
    page.locator("canvas").evaluate((c) => {
      const canvas = c as HTMLCanvasElement;
      const data = canvas
        .getContext("2d")!
        .getImageData(0, 0, canvas.width, canvas.height).data;
      return data.some((v, i) => i % 4 === 3 && v > 0);
    });
  // Comments appear after the 1.8s lead-in; fixed ones stay for a few seconds.
  await expect.poll(drawn, { timeout: 5000 }).toBe(true);
  // Identical-size resize (e.g. a DPI change) must not clear the canvas.
  await page.evaluate(() => (window as any).wideRenderer.resize(2560, 1080));
  expect(await drawn()).toBe(true);
  // Portrait resize keeps the comment and redraws it.
  await page.evaluate(() => (window as any).wideRenderer.resize(1080, 1920));
  expect(
    await page
      .locator("canvas")
      .evaluate((c) => [
        (c as HTMLCanvasElement).width,
        (c as HTMLCanvasElement).height,
      ]),
  ).toEqual([1080, 1920]);
  await expect.poll(drawn, { timeout: 3000 }).toBe(true);
});
