import NiconiComments, {
  type FormattedCommentInput,
} from "@xpadev-net/niconicomments";
import type { Comment } from "./types";
export function formatComment(
  comment: Comment,
  id: number,
  timeMs: number,
): FormattedCommentInput {
  return {
    id,
    vpos: Math.floor(timeMs / 10) + 180,
    content: comment.text,
    date: 0,
    owner: false,
    premium: true,
    mail: [
      comment.color,
      comment.size,
      comment.position === "top"
        ? "ue"
        : comment.position === "bottom"
          ? "shita"
          : "naka",
    ],
    user_id: 0,
  };
}
// Rotate timelines and image caches so a long presentation has bounded memory.
export class LiveRenderer {
  private renderer: NiconiComments;
  private surface!: InstanceType<
    typeof NiconiComments.internal.renderer.CanvasRenderer
  >;
  private epoch = performance.now();
  private rotatedAt = this.epoch;
  private recent: { at: number; comment: Comment; id: number }[] = [];
  private sequence = 0;
  private frame = 0;
  private fallback = 0;
  private disposed = false;
  constructor(
    private canvas: HTMLCanvasElement,
    private scale: number,
  ) {
    this.renderer = this.create([]);
  }
  private create(data: FormattedCommentInput[]) {
    // CanvasRenderer keeps the context transform when destroyed, and the next
    // NiconiComments instance multiplies it by the canvas scale.
    // Reset before every recreation (clear/rotation), especially on Retina.
    const context = this.canvas.getContext("2d");
    context?.setTransform(1, 0, 0, 1, 0, 0);
    context?.clearRect(0, 0, this.canvas.width, this.canvas.height);
    // An explicit 2D renderer can be destroyed/recreated on this canvas without
    // WebGL context loss; this is required by bounded-lifetime timeline rotation.
    this.surface = new NiconiComments.internal.renderer.CanvasRenderer(
      this.canvas,
    );
    // niconicomments 0.5 lays out a 1920x1080 stage scaled to the canvas height
    // and centered, so any canvas aspect ratio is supported without stretching.
    return new NiconiComments(this.surface, data, {
      format: "formatted",
      mode: "html5",
      scale: this.scale,
    });
  }
  // Resize the drawing surface in place (any aspect ratio); comments in flight
  // are kept and the viewport is re-evaluated on the next drawCanvas call.
  resize(width: number, height: number) {
    if (this.disposed) return;
    const w = Math.max(1, Math.round(width));
    const h = Math.max(1, Math.round(height));
    // setSize clears the canvas and resets its transform even for identical
    // dimensions, and drawCanvas only recovers when it sees a size change.
    // A DPI change that leaves the backing size unchanged must be a no-op.
    const current = this.surface.getSize();
    if (current.width === w && current.height === h) return;
    this.surface.setSize(w, h);
    if (this.recent.length > 0 && !this.frame) this.schedule();
  }
  add(comment: Comment) {
    if (this.disposed) return;
    const now = performance.now();
    this.recent = this.recent.filter((c) => now - c.at < 10000);
    if (this.recent.length >= 200) return;
    const id = ++this.sequence;
    this.recent.push({ at: now, comment, id });
    this.renderer.addComments(formatComment(comment, id, now - this.epoch));
    if (!this.frame) this.schedule();
  }
  private schedule() {
    this.frame = requestAnimationFrame(this.draw);
    // Nonactivating WebKit windows can stop animation frames while still visible.
    // Race a timer against the frame; only one callback draws and schedules next.
    this.fallback = window.setTimeout(this.draw, 100);
  }
  private cancelFrame() {
    cancelAnimationFrame(this.frame);
    clearTimeout(this.fallback);
    this.frame = this.fallback = 0;
  }
  private draw = () => {
    this.cancelFrame();
    if (this.disposed) return;
    const now = performance.now();
    this.recent = this.recent.filter((c) => now - c.at < 10000);
    if (this.recent.length === 0) {
      this.clear();
      return;
    }
    if (now - this.rotatedAt > 60000) {
      this.renderer.destroy();
      this.epoch = now - 10000;
      this.rotatedAt = now;
      this.renderer = this.create(
        this.recent.map((c) =>
          formatComment(c.comment, c.id, c.at - this.epoch),
        ),
      );
    }
    this.renderer.drawCanvas(Math.floor((now - this.epoch) / 10));
    this.schedule();
  };
  clear() {
    if (this.disposed) return;
    this.cancelFrame();
    this.recent = [];
    this.renderer.destroy();
    this.epoch = this.rotatedAt = performance.now();
    this.canvas
      .getContext("2d")
      ?.clearRect(0, 0, this.canvas.width, this.canvas.height);
    this.renderer = this.create([]);
  }
  destroy() {
    this.disposed = true;
    this.cancelFrame();
    this.renderer.destroy();
    this.recent = [];
    this.canvas
      .getContext("2d")
      ?.clearRect(0, 0, this.canvas.width, this.canvas.height);
  }
}
