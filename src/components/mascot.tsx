/**
 * Chũi — the app mascot: a mole in a miner's helmet, because moles dig tunnels.
 * The headlamp is meaningful: lit when the Gateway is up, dark when it is stopped.
 */
export type MascotMood = "sleep" | "happy" | "work" | "cheer" | "worry";

const FUR = "#a288b4", FUR_DARK = "#8a6f9e", FUR_LIGHT = "#bfa8cd";
const MUZZLE = "#f6eaf4", PINK = "#ff9db0", PINK_DARK = "#f27d95", INK = "#38293f";
const HELMET = "#3ccb8c", HELMET_DARK = "#22a56d", HELMET_LIGHT = "#8df0bf";

function Paw({ x, y, rotate = 0 }: { x: number; y: number; rotate?: number }) {
  return <g transform={`translate(${x} ${y}) rotate(${rotate})`}>
    <ellipse rx="17" ry="13" fill={PINK}/>
    {[-9, 0, 9].map(dx => <ellipse key={dx} cx={dx} cy="8" rx="4.6" ry="6.5" fill={PINK}/>)}
    <path d="M-4.5 6v6M4.5 6v6" stroke={PINK_DARK} strokeWidth="2.2" strokeLinecap="round"/>
  </g>;
}

function Eyes({ mood }: { mood: MascotMood }) {
  const line = { fill: "none", stroke: INK, strokeWidth: 4.5, strokeLinecap: "round" as const };
  if (mood === "sleep") return <g {...line}><path d="M61 104q7 6 14 0"/><path d="M125 104q7 6 14 0"/></g>;
  if (mood === "cheer") return <g {...line}><path d="M60 106q8-11 16 0"/><path d="M124 106q8-11 16 0"/></g>;
  return <g className="mascot-eyes">
    {[68, 132].map(cx => <g key={cx}><circle cx={cx} cy={mood === "worry" ? 106 : 103} r="7.5" fill={INK}/><circle cx={cx + 2.6} cy={mood === "worry" ? 103 : 100} r="2.7" fill="#fff"/></g>)}
    {mood === "worry" && <g {...line} strokeWidth={4}><path d="M56 97l12-6"/><path d="M144 97l-12-6"/></g>}
  </g>;
}

function Mouth({ mood }: { mood: MascotMood }) {
  const line = { fill: "none", stroke: INK, strokeWidth: 3.6, strokeLinecap: "round" as const, strokeLinejoin: "round" as const };
  if (mood === "sleep") return <ellipse cx="100" cy="133" rx="4" ry="4.5" fill={INK}/>;
  if (mood === "worry") return <path d="M89 135q5.5-6 11 0t11 0" {...line}/>;
  if (mood === "cheer") return <g><path d="M87 126h26q-1 17-13 17t-13-17z" fill={INK}/><path d="M93 138q7-5 14 0-3 5-7 5t-7-5z" fill={PINK_DARK}/><path d="M95 126h10v5.5q0 1.5-1.5 1.5h-7q-1.5-1.5-1.5z" fill="#fff"/></g>;
  return <g><path d="M96 129h8v6.5q0 1.5-1.5 1.5h-5q-1.5 0-1.5-1.5z" fill="#fff"/><path d="M87 126q6.5 7 13 1 6.5 6 13-1" {...line}/></g>;
}

export function Mascot({ mood = "happy", size = 140, lit = mood !== "sleep", title, className = "" }: {
  mood?: MascotMood; size?: number; lit?: boolean; title?: string; className?: string;
}) {
  const up = mood === "cheer";
  return <svg className={`mascot mascot-${mood} ${className}`} width={size} height={size} viewBox="0 0 200 200"
    role={title ? "img" : undefined} aria-label={title} aria-hidden={title ? undefined : true}>
    <ellipse className="mascot-hole" cx="100" cy="178" rx="84" ry="17"/>
    <g className="mascot-rise"><g className="mascot-lift"><g className="mascot-body">
      {up && <><path d="M46 140Q24 124 25 98" stroke={FUR_DARK} strokeWidth="21" strokeLinecap="round" fill="none"/><path d="M154 140q22-16 21-42" stroke={FUR_DARK} strokeWidth="21" strokeLinecap="round" fill="none"/></>}
      <path d="M37 180C32 120 46 58 100 58s68 62 63 122q-63 16-126 0z" fill={FUR}/>
      <path d="M37 180c-2-25-.5-50 7-72 2 30 8 56 24 78q-16-1.5-31-6z" fill={FUR_DARK} opacity=".45"/>
      <ellipse cx="100" cy="170" rx="34" ry="19" fill={FUR_LIGHT}/>
      <ellipse cx="54" cy="121" rx="10" ry="6.5" fill={PINK} opacity=".75"/>
      <ellipse cx="146" cy="121" rx="10" ry="6.5" fill={PINK} opacity=".75"/>
      <ellipse cx="100" cy="125" rx="31" ry="22" fill={MUZZLE}/>
      <Mouth mood={mood}/>
      <ellipse cx="100" cy="112" rx="14.5" ry="11" fill={PINK_DARK}/>
      <ellipse cx="95.5" cy="108" rx="5" ry="3" fill="#fff" opacity=".75"/>
      <Eyes mood={mood}/>
      <path d="M48 80C48 38 72 24 100 24s52 14 52 56z" fill={HELMET}/>
      <path d="M61 68c1-20 9-31 22-35" fill="none" stroke={HELMET_LIGHT} strokeWidth="6" strokeLinecap="round" opacity=".85"/>
      <rect x="38" y="74" width="124" height="14" rx="7" fill={HELMET_DARK}/>
      <circle cx="100" cy="51" r="17" fill={HELMET_DARK}/>
      <circle className="mascot-lamp" cx="100" cy="51" r="12.5" fill={lit ? "#ffd95e" : "#c3cfca"}/>
      <circle cx="96" cy="47" r="4" fill="#fff" opacity={lit ? .95 : .5}/>
      {lit && <g className="mascot-glow" stroke="#ffd95e" strokeWidth="5" strokeLinecap="round"><path d="M100 16V6"/><path d="M73 21l-5-9"/><path d="M127 21l5-9"/></g>}
      {up && <><Paw x={26} y={88} rotate={170}/><Paw x={174} y={88} rotate={190}/></>}
      {mood === "worry" && <path d="M160 92q9 13 0 18-9-5 0-18z" fill="#7cc8f5"/>}
    </g></g></g>
    <path className="mascot-mound" d="M14 180q8-13 22-10 10-9 24-3 14-7 27 1 13-6 26 0 13-8 27-1 14-6 24 3 14-3 22 10-10 14-86 14t-86-14z"/>
    <g className="mascot-paws" visibility={up ? "hidden" : undefined}><Paw x={57} y={167}/><Paw x={143} y={167}/></g>
    {mood === "sleep" && <g className="mascot-zzz" fill="none" strokeWidth="4.5" strokeLinecap="round" strokeLinejoin="round"><path d="M160 62h13l-13 15h13"/><path d="M179 34h10l-10 12h10"/></g>}
    {mood === "work" && <g className="mascot-dirt"><circle cx="22" cy="152" r="6"/><circle cx="36" cy="134" r="4"/><circle cx="178" cy="150" r="6"/><circle cx="167" cy="131" r="4"/></g>}
    {up && <g className="mascot-sparkle" fill="#ffd95e"><path d="M178 34l4 10 10 4-10 4-4 10-4-10-10-4 10-4z"/><path d="M22 30l3 7 7 3-7 3-3 7-3-7-7-3 7-3z"/></g>}
  </svg>;
}

/** Chũi seen from the side, small enough to dig through the route on the dashboard. */
export function MiniChui() {
  return <svg className="mini" viewBox="0 0 60 44" width="54" height="40" aria-hidden="true">
    <path className="mini-beam" d="M50 14 92 1v36L50 22z" fill="#ffd95e"/>
    <g className="mini-dirt" fill="#d9b08c"><circle cx="8" cy="30" r="2.6"/><circle cx="4" cy="24" r="1.8"/><circle cx="12" cy="22" r="1.6"/></g>
    <g className="mini-body">
      <path d="M7 31q-6-1-5-6" fill="none" stroke={PINK} strokeWidth="3" strokeLinecap="round"/>
      <path d="M5 33C5 19 17 13 30 14c14 0 24 7 26 15 1 5-5 8-12 8H12c-5 0-7-1-7-4z" fill={FUR}/>
      <path d="M5 33c0-6 2-10 6-13 0 8 4 14 12 17H12c-5 0-7-1-7-4z" fill={FUR_DARK} opacity=".5"/>
      <ellipse cx="46" cy="30" rx="9" ry="5.5" fill={MUZZLE}/>
      <circle cx="56" cy="27.5" r="3.8" fill={PINK_DARK}/>
      <circle cx="43" cy="22.5" r="2.3" fill={INK}/><circle cx="43.8" cy="21.7" r=".8" fill="#fff"/>
      <path d="M26 17C26 7 33 3 40 4c8 1 12 7 12 14z" fill={HELMET}/>
      <path d="M30 13c1-4 3-5 6-6" fill="none" stroke={HELMET_LIGHT} strokeWidth="2.2" strokeLinecap="round"/>
      <rect x="23" y="15.5" width="32" height="4.5" rx="2.25" fill={HELMET_DARK}/>
      <circle cx="49.5" cy="11.5" r="4" fill={HELMET_DARK}/><circle cx="50" cy="11.5" r="2.7" fill="#ffd95e"/>
      <ellipse cx="16" cy="37.5" rx="6" ry="3.2" fill={PINK}/>
    </g>
    <g className="mini-paw"><ellipse cx="46" cy="37" rx="7" ry="4.2" fill={PINK}/><path d="M50 35.5l3.5 1M50 38.5l3.5-.5" stroke={PINK_DARK} strokeWidth="1.3" strokeLinecap="round"/></g>
  </svg>;
}
