// 主窗口第二行左边的显示器标签栏：只列留在主窗口里的显示器（放到单独窗口里的显示器标签在那个窗口里）。
// 点标签切换显示器；桌面版里可以把标签拖出标签栏，松手在鼠标处开一个独立窗口（见 useTabDrag）。
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import type { DisplayInfo } from "../lib/api";
import { t, useT } from "../lib/i18n";
import type { RemoteSession } from "../lib/session";

/** 拖出标签栏要纵向移动多远（逻辑像素）才算脱离 */
export const POPOUT_DRAG_Y_THRESHOLD = 28;
/** 横向 / 纵向移动超过这个距离才算拖动，否则当作点击 */
const DRAG_SLOP = 5;

/** 标签文字：有型号时"显示屏 1 (DELL E1914H)"，没有时"显示屏 1" */
export function displayTabText(d: DisplayInfo): string {
  const n = d.index + 1;
  return d.label ? t("tab.displayLabel", { n, label: d.label }) : t("tab.display", { n });
}

interface Drag {
  index: number;
  pointerId: number;
  startX: number;
  startY: number;
  out: boolean;
}

export function DisplayTabBar({
  s,
  title,
  canDrag,
  dockHover,
  onFocus,
  onPopOutFailed,
}: {
  s: RemoteSession;
  /** 还没收到对方的显示器列表时（刚连上）显示的占位文字 */
  title: string;
  /** 桌面版：能把标签拖出去开窗口 */
  canDrag: boolean;
  /** 有弹出窗口的标签正拖在这个标签栏上：末尾显示"拖放到此处合并"的虚线槽 */
  dockHover: boolean;
  onFocus: () => void;
  onPopOutFailed: () => void;
}) {
  useT();
  const ref = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<{ index: number; x: number; y: number } | null>(null);
  const dragRef = useRef<Drag | null>(null);

  // 鼠标滚轮横向滚动（显示器多、型号长、窗口窄时）
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      el.scrollLeft += e.deltaY;
      e.preventDefault();
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  const docked = s.displays.filter((d) => !s.isPopped(d.index));
  const showingAll = s.allDisplays && s.shown.length > 1;
  // 单个显示器（主窗口里只剩一个）不能再拖出
  const draggable = canDrag && docked.length > 1;

  const onPointerDown = (e: ReactPointerEvent, d: DisplayInfo) => {
    if (e.button !== 0 || !draggable || !s.canPopOut(d.index)) return;
    dragRef.current = { index: d.index, pointerId: e.pointerId, startX: e.clientX, startY: e.clientY, out: false };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: ReactPointerEvent) => {
    const g = dragRef.current;
    if (!g || g.pointerId !== e.pointerId) return;
    const dy = Math.abs(e.clientY - g.startY);
    const dx = Math.abs(e.clientX - g.startX);
    if (!g.out && dy > POPOUT_DRAG_Y_THRESHOLD) g.out = true;
    if (g.out || dx > DRAG_SLOP) setDrag(g.out ? { index: g.index, x: e.clientX, y: e.clientY } : null);
  };
  const finish = (e: ReactPointerEvent, cancel: boolean) => {
    const g = dragRef.current;
    if (!g || g.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setDrag(null);
    (e.currentTarget as HTMLElement).releasePointerCapture?.(e.pointerId);
    if (g.out && !cancel) {
      // 拖出了标签栏：松手处开独立窗口（在这次用户手势里调用 popOut）
      suppressClick.current = true;
      if (!s.popOut(g.index, { screenX: e.screenX, screenY: e.screenY })) onPopOutFailed();
    }
  };
  const suppressClick = useRef(false);

  const tab = (d: DisplayInfo) => {
    const active = showingAll ? s.shown.includes(d.index) : d.index === s.currentDisplay;
    const tip = d.primary ? t("tab.primaryTip", { w: d.width, h: d.height }) : `${d.width}×${d.height}`;
    return (
      <button
        key={d.index}
        data-display-index={d.index}
        className={`display-tab ${active ? "active" : ""} ${drag?.index === d.index ? "dragging" : ""}`}
        title={tip}
        onMouseDown={(e) => e.preventDefault()}
        onPointerDown={(e) => onPointerDown(e, d)}
        onPointerMove={onPointerMove}
        onPointerUp={(e) => finish(e, false)}
        onPointerCancel={(e) => finish(e, true)}
        onClick={() => {
          if (suppressClick.current) {
            suppressClick.current = false;
            return;
          }
          s.selectDisplay(d.index);
          onFocus();
        }}
      >
        {displayTabText(d)}
      </button>
    );
  };

  return (
    <div className="display-tabs" ref={ref} data-dock-zone>
      {s.displays.length === 0 ? (
        <span className="display-tab active placeholder">{title}</span>
      ) : (
        docked.map(tab)
      )}
      {dockHover && <span className="display-tab dock-slot active">{t("tab.dockHint")}</span>}
      {drag && (
        <span className="tab-drag-ghost" style={{ left: drag.x + 12, top: drag.y + 12 }}>
          {t("tab.dragHint")}
        </span>
      )}
    </div>
  );
}
