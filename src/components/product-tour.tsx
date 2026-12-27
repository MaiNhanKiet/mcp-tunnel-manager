import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ArrowRight, CheckCircle2, X } from "lucide-react";
import { Mascot } from "@/components/mascot";
import { Button } from "@/components/ui/button";

export type TourSection = "dashboard" | "servers" | "environment" | "logs" | "settings";

export const TOUR_STEPS: ReadonlyArray<{ section: TourSection; target: string; title: string; description: string }> = [
  { section: "environment", target: "install", title: "Cài công cụ cần thiết", description: "Kiểm tra Node.js, Supergateway và CLI Tunnel đã chọn. Nếu còn thiếu, chọn Cài tất cả còn thiếu. Bạn có thể chọn thư mục cài đặt riêng cho từng công cụ." },
  { section: "settings", target: "tunnel-provider", title: "Chọn Tunnel", description: "Chọn ngrok hoặc Cloudflare. Với ngrok, cấu hình Authtoken và domain. Với Cloudflare, dùng Tunnel Token và Published application route trỏ đến OAuth Proxy. Không chia sẻ token." },
  { section: "servers", target: "add-mcp", title: "Cài đặt và thêm MCP", description: "Mở Kho MCP để tìm kiếm, cài package NPM, PyPI hoặc import MCPB. Bạn cũng có thể thêm cấu hình thủ công. Kiểm tra kết nối trước khi bật; dừng Gateway trước khi sửa profile." },
  { section: "settings", target: "oauth", title: "Bảo vệ kết nối bằng OAuth", description: "Giữ OAuth bật trước khi mở tunnel công khai. Khi ứng dụng AI yêu cầu cấp quyền, kiểm tra ứng dụng và mã xác nhận rồi mới cho phép." },
  { section: "dashboard", target: "gateway", title: "Khởi động Gateway", description: "Chọn Chạy Gateway để Supergateway phục vụ các MCP đã bật. Chỉ tiếp tục mở tunnel khi Gateway hiển thị Đang chạy." },
  { section: "dashboard", target: "tunnel", title: "Mở Tunnel", description: "Chọn Mở, sau đó đọc và xác nhận cảnh báo bảo mật. Khi Tunnel sẵn sàng, URL HTTPS sẽ xuất hiện tại Tổng quan." },
  { section: "dashboard", target: "endpoints", title: "Kiểm tra và sao chép địa chỉ MCP", description: "Dùng Kiểm tra để thử một MCP hoặc Kiểm tra tất cả để xem số lượng tools và lỗi kết nối local. Khi tunnel sẵn sàng, sao chép URL HTTPS của MCP cần dùng." },
  { section: "settings", target: "ai-client", title: "Kết nối ứng dụng AI", description: "Dùng thông tin trong thẻ Kết nối ứng dụng AI để thêm máy chủ MCP từ xa vào client hỗ trợ OAuth. Chỉ cấp quyền cho kết nối bạn nhận ra và kiểm tra mã xác nhận OAuth nếu được yêu cầu." },
  { section: "logs", target: "logs", title: "Theo dõi và xử lý lỗi", description: "Xem Nhật ký để biết tiến trình Gateway, Tunnel và lỗi MCP. Bạn có thể sao chép log để kiểm tra sự cố, nhưng hãy loại bỏ thông tin nhạy cảm trước khi chia sẻ." },
];

const STORAGE_KEY = "mcp-product-tour:v1";
export function readTourProgress(): number | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return 0;
    const data = JSON.parse(raw) as { status?: string; step?: number };
    if (data.status === "completed" || data.status === "skipped") return null;
    if (typeof data.step === "number" && Number.isInteger(data.step)) {
      return Math.max(0, Math.min(TOUR_STEPS.length - 1, data.step));
    }
  } catch { /* Storage is optional. */ }
  return 0;
}
export function saveTourProgress(status: "active" | "completed" | "skipped", step: number) {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify({ status, step })); } catch { /* Storage is optional. */ }
}

type Rect = { x: number; y: number; w: number; h: number };
type Geometry = { highlight: Rect | null; left: number; top: number; ready: boolean };
const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), Math.max(min, max));

export function positionTour(rect: Rect | null, vw: number, vh: number, pw: number, ph: number) {
  const margin = 16, gap = 18;
  if (!rect) return { left: Math.max(margin, (vw - pw) / 2), top: Math.max(margin, (vh - ph) / 2) };
  const right = rect.x + rect.w, bottom = rect.y + rect.h;
  const spaces = [
    { side: "right", room: vw - margin - right - gap, need: pw },
    { side: "left", room: rect.x - margin - gap, need: pw },
    { side: "bottom", room: vh - margin - bottom - gap, need: ph },
    { side: "top", room: rect.y - margin - gap, need: ph },
  ];
  const side = (spaces.find(s => s.room >= s.need) ?? [...spaces].sort((a,b) => (b.room - b.need) - (a.room - a.need))[0]).side;
  const x = side === "right" ? right + gap : side === "left" ? rect.x - gap - pw : rect.x + (rect.w - pw) / 2;
  const y = side === "bottom" ? bottom + gap : side === "top" ? rect.y - gap - ph : rect.y + (rect.h - ph) / 2;
  return { left: clamp(x, margin, vw - pw - margin), top: clamp(y, margin, vh - ph - margin) };
}

export function ProductTour({ index, onStep, onClose }: {
  index: number; onStep: (index: number) => void; onClose: (completed: boolean) => void;
}) {
  const step = TOUR_STEPS[index];
  const last = index === TOUR_STEPS.length - 1;
  const card = useRef<HTMLDivElement>(null);
  const nextButton = useRef<HTMLButtonElement>(null);
  const [geometry, setGeometry] = useState<Geometry>({ highlight: null, left: 0, top: 0, ready: false });

  // Prevent actions behind the overlay; restore normal keyboard access on close.
  useEffect(() => {
    const shell = document.querySelector<HTMLElement>(".app-shell");
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const oldInert = shell?.inert ?? false;
    if (shell) shell.inert = true;
    return () => {
      if (shell) shell.inert = oldInert;
      if (previous?.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);

  useLayoutEffect(() => {
    let frame = 0, firstFrame = 0, secondFrame = 0;
    let observer: ResizeObserver | undefined;
    let target: HTMLElement | null = null;
    let disposed = false;
    const measure = () => {
      if (disposed || !card.current) return;
      const vw = window.innerWidth, vh = window.innerHeight;
      const r = target?.getBoundingClientRect();
      const clip = target?.closest(".main")?.getBoundingClientRect();
      let highlight: Rect | null = null;
      if (r && r.width > 0 && r.height > 0) {
        const x = Math.max(6, clip?.left ?? 0, r.left - 7);
        const y = Math.max(6, clip?.top ?? 0, r.top - 7);
        const right = Math.min(vw - 6, clip?.right ?? vw, r.right + 7);
        const bottom = Math.min(vh - 6, clip?.bottom ?? vh, r.bottom + 7);
        if (right > x && bottom > y) highlight = { x, y, w: right - x, h: bottom - y };
      }
      const pos = positionTour(highlight, vw, vh, card.current.offsetWidth, card.current.offsetHeight);
      setGeometry({ highlight, ...pos, ready: true });
    };
    const schedule = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(measure); };
    // Two frames allow the selected tab and its normal scroll reset to finish.
    setGeometry(g => ({ ...g, ready: false }));
    firstFrame = requestAnimationFrame(() => {
      secondFrame = requestAnimationFrame(() => {
        if (disposed) return;
        target = document.querySelector<HTMLElement>('[data-tour="' + step.target + '"]');
        target?.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
        observer = new ResizeObserver(schedule);
        if (target) observer.observe(target);
        if (card.current) observer.observe(card.current);
        measure();
        nextButton.current?.focus({ preventScroll: true });
      });
    });
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    return () => {
      disposed = true;
      cancelAnimationFrame(firstFrame); cancelAnimationFrame(secondFrame); cancelAnimationFrame(frame);
      observer?.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
    };
  }, [index, step.target]);

  const goNext = () => last ? onClose(true) : onStep(index + 1);
  const goBack = () => { if (index > 0) onStep(index - 1); };
  const highlight = geometry.ready ? geometry.highlight : null;
  return createPortal(
    <div className="product-tour-overlay">
      <div className="product-tour-catcher" aria-hidden="true"/>
      {highlight ? <div className="product-tour-spotlight" aria-hidden="true" style={{ left: highlight.x, top: highlight.y, width: highlight.w, height: highlight.h }}/> : <div className="product-tour-dim" aria-hidden="true"/>}
      <div ref={card} role="dialog" aria-modal="true" aria-labelledby="product-tour-title" aria-describedby="product-tour-description" className="product-tour-card" style={{ left: geometry.left, top: geometry.top, visibility: geometry.ready ? "visible" : "hidden" }}
        onKeyDown={event => {
          if (event.key === "Escape") { event.preventDefault(); onClose(false); }
          else if (event.key === "ArrowRight") { event.preventDefault(); goNext(); }
          else if (event.key === "ArrowLeft") { event.preventDefault(); goBack(); }
          else if (event.key === "Tab") {
            const buttons = Array.from(card.current?.querySelectorAll<HTMLButtonElement>("button:not([disabled])") ?? []);
            if (!buttons.length) return;
            const first = buttons[0], last = buttons[buttons.length - 1];
            if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
            else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
          }
        }}>
        <div className="product-tour-header">
          <Mascot mood={last ? "cheer" : "happy"} size={66}/>
          <div>
            <div className="product-tour-step" aria-live="polite">Bước {index + 1}/{TOUR_STEPS.length}</div>
            <div className="product-tour-progress" aria-hidden="true">
              {TOUR_STEPS.map((_, i) => <span key={i} className={i <= index ? "done" : ""}/>)}
            </div>
          </div>
          <button type="button" className="product-tour-close" aria-label="Đóng hướng dẫn" title="Đóng hướng dẫn (Esc)" onClick={() => onClose(false)}><X size={17}/></button>
        </div>
        <div key={index} className="product-tour-content">
          <h2 id="product-tour-title">{step.title}</h2>
          <p id="product-tour-description">{step.description}</p>
        </div>
        <div className="product-tour-footer">
          <button type="button" className="product-tour-skip" onClick={() => onClose(false)}>Bỏ qua</button>
          <div className="product-tour-navigation">
            <Button type="button" variant="secondary" className="btn btn-secondary" disabled={index === 0} onClick={goBack}><ArrowLeft size={14}/> Quay lại</Button>
            <Button ref={nextButton} type="button" className="btn btn-primary" onClick={goNext}>{last ? <><CheckCircle2 size={15}/> Tôi đã hiểu</> : <>Tiếp theo <ArrowRight size={14}/></>}</Button>
          </div>
        </div>
      </div>
    </div>, document.body
  );
}