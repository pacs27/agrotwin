// One floating card that explains what is under the cursor (a node, a port, an op of the palette),
// after a short pause so that it does not flicker while the cursor crosses the canvas.

const DELAY_MS = 250;

export class Tip {
  private el: HTMLDivElement;
  private timer: number | undefined;
  private key: string | undefined;

  constructor() {
    this.el = document.createElement("div");
    this.el.className = "tip";
    this.el.hidden = true;
    document.body.append(this.el);
  }

  /** Shows `html` near the cursor; the same `key` again only moves the card. */
  show(key: string, html: () => string, e: { clientX: number; clientY: number }): void {
    if (key !== this.key) {
      this.hide();
      this.key = key;
      this.timer = window.setTimeout(() => {
        this.el.innerHTML = html();
        this.el.hidden = false;
        this.place(e);
      }, DELAY_MS);
    }
    if (!this.el.hidden) this.place(e);
  }

  hide(): void {
    window.clearTimeout(this.timer);
    this.key = undefined;
    this.el.hidden = true;
  }

  private place(e: { clientX: number; clientY: number }): void {
    const r = this.el.getBoundingClientRect();
    const x = e.clientX + 16 + r.width > window.innerWidth ? e.clientX - r.width - 12 : e.clientX + 16;
    const y = Math.min(e.clientY + 16, window.innerHeight - r.height - 8);
    this.el.style.left = `${Math.max(8, x)}px`;
    this.el.style.top = `${Math.max(8, y)}px`;
  }
}
