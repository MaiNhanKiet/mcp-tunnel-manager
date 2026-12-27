import { useEffect, useState, type ReactNode } from "react";
import { Mascot, MiniChui, type MascotMood } from "@/components/mascot";

export type Station = { icon: ReactNode; name: string; note: string; state: "" | "on" | "wait" | "bad"; title?: string };
type Miner = { pipe: number; run: boolean } | null;

const DIVE = 280, RUN = 380, ARRIVE = 720, REFILL = 140, AT_ROCK = 1100, POP = 520;

/**
 * Plays the tunnel towards the real state, one stretch at a time.
 * `reached` is how many stretches are truly connected; what is drawn may lag behind it, never lead it.
 * Mounting shows the current state at once, so only changes the user can watch are animated.
 */
function useDig(ready: boolean, reached: number, digging: boolean, blocked: boolean) {
  const [calm] = useState(() => window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  const [seen, setSeen] = useState(ready);
  const [dug, setDug] = useState(reached);
  const [miner, setMiner] = useState<Miner>(null);
  const [popped, setPopped] = useState(-1);
  if ((ready && !seen) || (calm && dug !== reached)) { setSeen(ready); setDug(reached); }

  const refill = reached < dug, arriving = reached > dug, working = arriving || digging;
  useEffect(() => {
    if (calm || !seen) return;
    const next: [number, () => void] | null =
      refill ? [REFILL, () => { setMiner(null); setDug(dug - 1); }]
      : !working ? miner && [blocked ? AT_ROCK : 0, () => setMiner(null)]
      : !miner ? [DIVE, () => setMiner({ pipe: 0, run: dug > 0 })]
      : miner.run ? [RUN, () => setMiner({ pipe: miner.pipe + 1, run: miner.pipe + 1 < dug })]
      : arriving ? [ARRIVE, () => {
          setDug(dug + 1); setPopped(dug + 1);
          setMiner(reached > dug + 1 || digging ? { pipe: dug + 1, run: false } : null);
        }]
      : null;
    if (!next) return;
    const timer = setTimeout(next[1], next[0]);
    return () => clearTimeout(timer);
    // `reached` only matters through refill/arriving; a later milestone must not restart the current stretch.
  }, [calm, seen, refill, arriving, working, digging, blocked, dug, miner]);
  useEffect(() => {
    if (popped < 0) return;
    const timer = setTimeout(() => setPopped(-1), POP);
    return () => clearTimeout(timer);
  }, [popped]);

  return { dug, miner, popped, underground: !calm && seen && (working || miner !== null), arriving: arriving && (calm || miner?.run === false) };
}

function Rock() {
  return <svg className="rock" viewBox="0 0 34 30" width="34" height="30" aria-hidden="true">
    <path d="M3 27 1 17 8 6l10-5 11 6 4 11-3 9z" fill="#8d8597"/>
    <path d="M8 6l10-5 11 6-9 5z" fill="#b5adbf"/>
    <path d="M20 12l-4 7 5 8" fill="none" stroke="#5f576b" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"/>
  </svg>;
}

/** Dashboard header: Chũi above ground, the route to the Internet below it. */
export function DigHero({ ready, mood, lit, reached, digging, blocked, stations, children }: {
  ready: boolean; mood: MascotMood; lit: boolean; reached: number; digging: boolean; blocked: boolean; stations: Station[]; children: ReactNode;
}) {
  const { dug, miner, popped, underground, arriving } = useDig(ready, reached, digging, blocked);
  const last = stations.length - 2;
  const pipe = (i: number) => {
    if (i < dug) return "on";
    if (blocked && i === last) return dug === last ? "blocked" : "rocky";
    if (i !== dug || miner?.run || (underground && !miner)) return "";
    return arriving ? "arriving" : digging ? "digging" : "";
  };
  return <section className="hero">
    <div className="hero-top">
      <Mascot mood={mood} lit={lit} size={148} className={underground ? "is-under" : ""}/>
      <div className="hero-copy" aria-live="polite">{children}</div>
    </div>
    <ol className="route" aria-label="Đường đi từ máy bạn ra Internet">
      {stations.flatMap((s, i) => [
        i > 0 && <li key={`pipe-${i}`} className={`route-pipe ${pipe(i - 1)}`} aria-hidden="true">
          <span className="tunnel"/>
          {blocked && i - 1 === last && <Rock/>}
          {miner?.pipe === i - 1 && <span className={`miner${miner.run ? " run" : ""}`}><MiniChui/></span>}
        </li>,
        // A station lights up when Chũi gets there, not a moment before the tunnel does.
        <li key={s.name + i} className={`route-node ${s.state === "on" && i > dug ? "wait" : s.state}${popped === i ? " pop" : ""}`} title={s.title}>
          <span className="route-icon">{s.icon}</span><div><b>{s.name}</b><small>{s.note}</small></div>
        </li>,
      ])}
    </ol>
  </section>;
}
