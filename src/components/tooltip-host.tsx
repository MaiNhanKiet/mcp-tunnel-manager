import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

type Tip = { text: string; box: DOMRect; x: number; warm: boolean };
const EDGE = 8, GAP = 9;

/**
 * One themed bubble for every `title` in the app, in place of the grey Windows one.
 * Elements keep using a plain `title`; it is blanked only while the pointer is on them.
 */
export function TooltipHost() {
  const [tip, setTip] = useState<Tip | null>(null);
  const bubble = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let target: HTMLElement | null = null, text = "", timer = 0, shown = false, hiddenAt = -1e9, x = 0;
    const show = (warm: boolean) => {
      if (!target?.isConnected || !text) return;
      shown = true;
      setTip({ text, box: target.getBoundingClientRect(), x, warm });
    };
    const hide = () => {
      clearTimeout(timer);
      if (shown) hiddenAt = performance.now();
      shown = false;
      setTip(null);
    };
    // The text can change under the pointer (theme button, copied, on/off).
    const watcher = new MutationObserver(() => {
      const next = target?.getAttribute("title");
      if (next === "") return;
      text = next ?? "";
      if (!text) { target = null; watcher.disconnect(); hide(); return; }
      target?.setAttribute("title", "");
      if (shown) show(true);
    });
    const leave = () => {
      watcher.disconnect();
      if (target && target.getAttribute("title") === "") target.setAttribute("title", text);
      target = null;
      hide();
    };
    /** The full text is already readable, so a bubble would only repeat it. */
    const repeats = (el: HTMLElement) => el.innerText?.trim() === text.trim() && el.scrollWidth <= el.clientWidth;
    const over = (e: PointerEvent) => {
      if (e.pointerType === "touch" || !(e.target instanceof Element)) return;
      const next = e.target.closest<HTMLElement>("[title]");
      if (next === target) return;
      leave();
      const found = next?.getAttribute("title")?.trim();
      if (!next || !found) return;
      target = next; text = found;
      const skip = repeats(next);
      next.setAttribute("title", "");
      watcher.observe(next, { attributes: true, attributeFilter: ["title"] });
      if (skip) return;
      const warm = performance.now() - hiddenAt < 300;
      timer = window.setTimeout(() => show(warm), warm ? 0 : 380);
    };
    const move = (e: PointerEvent) => { x = e.clientX; };
    const out = (e: PointerEvent) => { if (!e.relatedTarget) leave(); };
    // Keyboard users get the same bubble. The title stays in place so screen readers still read it.
    const focus = (e: FocusEvent) => {
      if (!(e.target instanceof HTMLElement) || !e.target.matches("[title]:focus-visible")) return;
      leave();
      const found = e.target.title.trim();
      if (!found) return;
      const box = e.target.getBoundingClientRect();
      shown = true;
      setTip({ text: found, box, x: box.left + box.width / 2, warm: false });
    };
    const key = (e: KeyboardEvent) => { if (e.key !== "Tab") hide(); };
    document.addEventListener("pointerover", over);
    document.addEventListener("pointermove", move, { passive: true });
    document.addEventListener("pointerout", out);
    document.addEventListener("pointerdown", hide, true);
    document.addEventListener("focusin", focus);
    document.addEventListener("focusout", hide);
    document.addEventListener("keydown", key, true);
    document.addEventListener("scroll", hide, true);
    window.addEventListener("blur", leave);
    window.addEventListener("resize", hide);
    return () => {
      leave();
      document.removeEventListener("pointerover", over);
      document.removeEventListener("pointermove", move);
      document.removeEventListener("pointerout", out);
      document.removeEventListener("pointerdown", hide, true);
      document.removeEventListener("focusin", focus);
      document.removeEventListener("focusout", hide);
      document.removeEventListener("keydown", key, true);
      document.removeEventListener("scroll", hide, true);
      window.removeEventListener("blur", leave);
      window.removeEventListener("resize", hide);
    };
  }, []);

  useLayoutEffect(() => {
    const el = bubble.current;
    if (!el || !tip) return;
    const { box } = tip, w = el.offsetWidth, h = el.offsetHeight;
    // A wide row points at the pointer, a button at its own middle.
    const middle = box.width > 240 ? Math.min(Math.max(tip.x, box.left + 14), box.right - 14) : box.left + box.width / 2;
    const left = Math.min(Math.max(middle - w / 2, EDGE), Math.max(EDGE, window.innerWidth - w - EDGE));
    const above = box.top - GAP - h >= EDGE;
    el.style.left = `${Math.round(left)}px`;
    el.style.top = `${Math.round(above ? box.top - GAP - h : Math.min(box.bottom + GAP, window.innerHeight - h - EDGE))}px`;
    el.style.setProperty("--tip-x", `${Math.round(Math.min(Math.max(middle - left, 16), w - 16))}px`);
    el.dataset.side = above ? "top" : "bottom";
  }, [tip]);

  if (!tip) return null;
  return createPortal(<div ref={bubble} className={`tip${tip.warm ? " is-warm" : ""}`} aria-hidden="true">{tip.text}</div>, document.body);
}
