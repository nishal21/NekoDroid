// Local match for bim.app. The pictures come from the APK. libbim.so is not executed.

const W = 13;
const H = 15;
const FUSE = 3;
const FLAME = 0.8;
const SPEED = 3.2;
const PAD_X = 0.24;
const PAD_Y = 0.86;
const BOMB_X = 0.84;
const BOMB_Y = 0.86;

type Cell = 'empty' | 'wall' | 'crate' | 'bomb' | 'bombup' | 'flameup';
type Dir = 'up' | 'down' | 'left' | 'right';

interface Frame {
  img: HTMLImageElement;
  x: number;
  y: number;
  w: number;
  h: number;
  rot: boolean;
}

interface Sprite {
  name: string;
  flip: boolean;
}

interface Player {
  x: number;
  y: number;
  dir: Dir;
  alive: boolean;
  cap: number;
  strength: number;
  pass: Set<string>;
  color: number;
}

interface Bomb {
  x: number;
  y: number;
  fuse: number;
  strength: number;
  owner: number;
  gone: boolean;
}

interface Flame {
  x: number;
  y: number;
  life: number;
}

export interface BimHandle {
  stop: () => void;
}

const WALK: Record<number, Record<Dir, Sprite[]>> = {
  1: {
    down: seq(1, 'front', ['0-4', '1-m5', '2-m6', '3-m7', '0-4'], [false, false, false, false, false], true),
    up: seq(1, 'back', ['0-4', '1-3-m5-m7', '2-m6', '1-3-m5-m7', '0-4'], [false, false, false, false, false], true),
    left: side(1, false),
    right: side(1, true),
  },
  2: {
    down: seq(2, 'front', ['0-4', '1-m5', '2-m6', '3-m7', '0-4'], [false, false, false, false, false], true),
    up: seq(2, 'back', ['0-4', '1-3-m5-m7', '2-m6', '1-3-m5-m7', '0-4'], [false, false, false, false, false], true),
    left: side(2, false),
    right: side(2, true),
  },
};

function seq(n: number, facing: string, parts: string[], flips: boolean[], mirror: boolean): Sprite[] {
  const out: Sprite[] = parts.map((part, i) => ({ name: `sprites/player/${n}-walk-${facing}-${part}.png`, flip: flips[i] }));
  if (mirror) {
    for (let i = 1; i < parts.length - 1; i++) out.push({ name: `sprites/player/${n}-walk-${facing}-${parts[i]}.png`, flip: true });
  }
  return out;
}

function side(n: number, flip: boolean): Sprite[] {
  const parts = ['0-4', '1-3', '2', '1-3', '0-4', '5-7', '6', '5-7'];
  return parts.map((part) => ({ name: `sprites/player/${n}-walk-side-${part}.png`, flip }));
}

function parsePlist(xml: string, img: HTMLImageElement, into: Map<string, Frame>) {
  const re = /<key>(sprites\/[^<]+)<\/key>\s*<dict>([\s\S]*?)<\/dict>/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(xml))) {
    const frame = m[2].match(/<key>textureRect<\/key>\s*<string>\{\{\s*(\d+)\s*,\s*(\d+)\s*\}\s*,\s*\{\s*(\d+)\s*,\s*(\d+)\s*\}\}<\/string>/);
    if (!frame) continue;
    into.set(m[1], {
      img,
      x: Number(frame[1]),
      y: Number(frame[2]),
      w: Number(frame[3]),
      h: Number(frame[4]),
      rot: /<key>textureRotated<\/key>\s*<true\s*\/>/.test(m[2]),
    });
  }
}

function imageOf(bytes: Uint8Array, urls: string[]): Promise<HTMLImageElement> {
  const url = URL.createObjectURL(new Blob([bytes.slice()], { type: 'image/png' }));
  urls.push(url);
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error('sprite'));
    img.src = url;
  });
}

export function mountBim(body: HTMLElement, readAsset: (path: string) => Uint8Array): BimHandle {
  const urls: string[] = [];
  const root = document.createElement('div');
  root.className = 'bim-play';
  root.dataset.state = 'loading';
  const canvas = document.createElement('canvas');
  canvas.tabIndex = 0;
  const hud = document.createElement('div');
  hud.className = 'bim-hud';
  hud.textContent = 'Loading match…';
  const again = document.createElement('button');
  again.className = 'bim-again';
  again.type = 'button';
  again.textContent = 'Again';
  again.hidden = true;
  root.append(canvas, hud, again);
  body.appendChild(root);

  let alive = true;
  let raf = 0;
  const keys = new Set<string>();
  const onKey = (ev: KeyboardEvent) => {
    if (ev.type === 'keyup') keys.delete(ev.code);
    else keys.add(ev.code);
  };
  window.addEventListener('keydown', onKey);
  window.addEventListener('keyup', onKey);

  const stop = () => {
    alive = false;
    window.clearInterval(raf);
    window.removeEventListener('keydown', onKey);
    window.removeEventListener('keyup', onKey);
    urls.forEach((u) => URL.revokeObjectURL(u));
    root.remove();
  };

  void start().catch((err: unknown) => {
    hud.textContent = `Match failed: ${err}`;
    root.dataset.state = 'error';
  });

  return { stop };

  async function start() {
    const frames = new Map<string, Frame>();
    const sheets = [1, 2, 3];
    const loaded = await Promise.all(
      sheets.map(async (n) => {
        const [png, xml] = await Promise.all([
          imageOf(readAsset(`assets/sprite-sheet-${n}.png`), urls),
          Promise.resolve(new TextDecoder().decode(readAsset(`assets/sprite-sheet-${n}.plist`))),
        ]);
        return { png, xml };
      }),
    );
    for (const sheet of loaded) parsePlist(sheet.xml, sheet.png, frames);
    let grass: HTMLImageElement | null = null;
    try {
      grass = await imageOf(readAsset('assets/texture/grass.png'), urls);
    } catch {
      grass = null;
    }
    if (!alive) return;
    play(frames, grass);
  }

  function play(frames: Map<string, Frame>, grass: HTMLImageElement | null) {
    const grid = makeArena();
    const players: Player[] = [
      player(1.5, 1.5, 1),
      player(W - 1.5, H - 1.5, 2),
    ];
    const bombs: Bomb[] = [];
    const flames: Flame[] = [];
    let ended = '';
    let last = performance.now();
    let spaceWas = false;
    let enterWas = false;
    let padBombWas = false;
    const pad = { x: 0, y: 0, bomb: false };

    again.addEventListener('click', () => {
      stop();
      mountBim(body, readAsset);
    });

    const onPointer = (ev: PointerEvent) => {
      const rect = canvas.getBoundingClientRect();
      const x = (ev.clientX - rect.left) / rect.width;
      const y = (ev.clientY - rect.top) / rect.height;
      if (ev.type === 'pointerup' || ev.type === 'pointercancel') {
        pad.x = 0;
        pad.y = 0;
        pad.bomb = false;
        return;
      }
      pad.bomb = Math.hypot(x - BOMB_X, y - BOMB_Y) < 0.1;
      if (x < 0.34 && y > 0.7) {
        pad.x = Math.abs(x - PAD_X) > Math.abs(y - PAD_Y) ? Math.sign(x - PAD_X) : 0;
        pad.y = Math.abs(y - PAD_Y) >= Math.abs(x - PAD_X) ? Math.sign(y - PAD_Y) : 0;
      } else if (!pad.bomb) {
        pad.x = 0;
        pad.y = 0;
      }
    };
    canvas.addEventListener('pointerdown', onPointer);
    canvas.addEventListener('pointermove', onPointer);
    canvas.addEventListener('pointerup', onPointer);
    canvas.addEventListener('pointercancel', onPointer);

    const tick = () => {
      if (!alive) return;
      const now = performance.now();
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (!ended) {
        gridRef = grid;
        const mx = axis(keys, 'KeyA', 'KeyD', pad.x);
        const my = axis(keys, 'KeyW', 'KeyS', pad.y);
        move(players[0], mx, my, dt);
        move(players[1], axis(keys, 'ArrowLeft', 'ArrowRight', 0), axis(keys, 'ArrowUp', 'ArrowDown', 0), dt);
        const space = keys.has('Space');
        const enter = keys.has('Enter');
        if ((space && !spaceWas) || (pad.bomb && !padBombWas)) drop(players[0], bombs, grid);
        if (enter && !enterWas) drop(players[1], bombs, grid);
        spaceWas = space;
        enterWas = enter;
        padBombWas = pad.bomb;
        for (const b of bombs) {
          if (b.gone) continue;
          b.fuse -= dt;
          if (b.fuse <= 0) blast(b, grid, bombs, flames);
        }
        for (const f of flames) f.life -= dt;
        burn(players, flames);
        ended = winner(players);
      }
      draw(frames, grass, grid, players, bombs, flames, ended);
      publish(players, bombs, ended);
    };
    raf = window.setInterval(tick, 16);

    function publish(ps: Player[], bs: Bomb[], end: string) {
      const p = ps[0];
      root.dataset.state = end ? 'over' : 'play';
      root.dataset.px = p.x.toFixed(2);
      root.dataset.py = p.y.toFixed(2);
      root.dataset.bombs = String(bs.filter((b) => !b.gone).length);
      root.dataset.alive = String(ps.filter((pl) => pl.alive).length);
      hud.textContent = end || 'WASD Space · Arrows Enter';
      again.hidden = !end;
    }

    function draw(
      atlas: Map<string, Frame>,
      floor: HTMLImageElement | null,
      cells: Cell[][],
      ps: Player[],
      bs: Bomb[],
      fs: Flame[],
      end: string,
    ) {
      const rect = canvas.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const pw = Math.max(1, Math.floor(rect.width * dpr));
      const ph = Math.max(1, Math.floor(rect.height * dpr));
      if (canvas.width !== pw || canvas.height !== ph) {
        canvas.width = pw;
        canvas.height = ph;
      }
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      const cell = Math.floor(Math.min(pw / W, ph / H));
      const ox = Math.floor((pw - cell * W) / 2);
      const oy = Math.floor((ph - cell * H) / 2);
      ctx.fillStyle = '#16301a';
      ctx.fillRect(0, 0, pw, ph);
      for (let y = 0; y < H; y++) {
        for (let x = 0; x < W; x++) {
          const dx = ox + x * cell;
          const dy = oy + y * cell;
          if (floor) ctx.drawImage(floor, dx, dy, cell, cell);
          const t = cells[y][x];
          if (t === 'wall') sprite(ctx, atlas, 'sprites/solid-wall.png', dx, dy, cell, cell, false);
          else if (t === 'crate') sprite(ctx, atlas, 'sprites/crate/idle.png', dx, dy, cell, cell, false);
          else if (t === 'bombup') sprite(ctx, atlas, 'sprites/power-up-bomb.png', dx, dy, cell, cell, false);
          else if (t === 'flameup') sprite(ctx, atlas, 'sprites/power-up-flame.png', dx, dy, cell, cell, false);
        }
      }
      for (const f of fs) {
        if (f.life <= 0) continue;
        const frame = Math.min(10, Math.floor(((FLAME - f.life) / FLAME) * 11));
        sprite(ctx, atlas, `sprites/flame/center-${frame}.png`, ox + f.x * cell, oy + f.y * cell, cell, cell, false);
      }
      for (const b of bs) {
        if (b.gone) continue;
        sprite(ctx, atlas, 'sprites/bomb.png', ox + b.x * cell, oy + b.y * cell, cell, cell, false);
      }
      for (const p of ps) {
        if (!p.alive) continue;
        const clip = WALK[p.color][p.dir];
        const moving = Math.abs(p.x - snap(p.x)) > 0.02 || Math.abs(p.y - snap(p.y)) > 0.02 || held(p);
        const spr = moving ? clip[Math.floor(performance.now() / 90) % clip.length] : clip[0];
        const s = cell * 1.35;
        sprite(ctx, atlas, spr.name, ox + p.x * cell - s / 2, oy + p.y * cell - s * 0.72, s, s, spr.flip);
      }
      const s = Math.floor(Math.min(pw, ph) * 0.072);
      const cx = pw * PAD_X;
      const cy = ph * PAD_Y;
      sprite(ctx, atlas, 'sprites/ui/directional-pad-up.png', cx - s, cy - s * 2.05, s * 2, s, false);
      sprite(ctx, atlas, 'sprites/ui/directional-pad-down.png', cx - s, cy + s * 1.05, s * 2, s, false);
      sprite(ctx, atlas, 'sprites/ui/directional-pad-left.png', cx - s * 2.05, cy - s, s, s * 2, false);
      sprite(ctx, atlas, 'sprites/ui/directional-pad-right.png', cx + s * 1.05, cy - s, s, s * 2, false);
      const bombSize = Math.floor(s * 1.7);
      sprite(ctx, atlas, 'sprites/ui/bomb-button.png', pw * BOMB_X - bombSize / 2, ph * BOMB_Y - bombSize / 2, bombSize, bombSize, false);
      if (end) {
        ctx.fillStyle = 'rgba(0,0,0,0.45)';
        ctx.fillRect(0, 0, pw, ph);
      }
    }

    function held(p: Player): boolean {
      if (p.color === 1) return keys.has('KeyA') || keys.has('KeyD') || keys.has('KeyW') || keys.has('KeyS') || pad.x !== 0 || pad.y !== 0;
      return keys.has('ArrowLeft') || keys.has('ArrowRight') || keys.has('ArrowUp') || keys.has('ArrowDown');
    }
  }
}

function snap(v: number): number {
  return Math.floor(v) + 0.5;
}

function player(x: number, y: number, color: number): Player {
  return { x, y, dir: 'down', alive: true, cap: 1, strength: 1, pass: new Set(), color };
}

function makeArena(): Cell[][] {
  const grid: Cell[][] = [];
  for (let y = 0; y < H; y++) {
    const row: Cell[] = [];
    for (let x = 0; x < W; x++) {
      const border = x === 0 || y === 0 || x === W - 1 || y === H - 1;
      const pillar = x % 2 === 0 && y % 2 === 0;
      row.push(border || pillar ? 'wall' : 'empty');
    }
    grid.push(row);
  }
  const clear = new Set(['1,1', '2,1', '1,2', '11,1', '10,1', '11,2', '1,13', '2,13', '1,12', '11,13', '10,13', '11,12']);
  for (let y = 1; y < H - 1; y++) {
    for (let x = 1; x < W - 1; x++) {
      if (grid[y][x] !== 'empty' || clear.has(`${x},${y}`)) continue;
      if (Math.random() < 0.8) grid[y][x] = 'crate';
    }
  }
  return grid;
}

function axis(keys: Set<string>, neg: string, pos: string, pad: number): number {
  let v = pad;
  if (keys.has(neg)) v -= 1;
  if (keys.has(pos)) v += 1;
  return Math.max(-1, Math.min(1, v));
}

function move(p: Player, mx: number, my: number, dt: number) {
  if (!p.alive) return;
  if (mx !== 0) p.dir = mx < 0 ? 'left' : 'right';
  else if (my !== 0) p.dir = my < 0 ? 'up' : 'down';
  const step = SPEED * dt;
  tryStep(p, mx * step, 0);
  tryStep(p, 0, my * step);
  for (const cell of [...p.pass]) {
    const [sx, sy] = cell.split(',').map(Number);
    if (!overlaps(p, sx, sy)) p.pass.delete(cell);
  }
  pickup(p);
}

function tryStep(p: Player, dx: number, dy: number) {
  const nx = p.x + dx;
  const ny = p.y + dy;
  if (free(p, nx, ny)) {
    p.x = nx;
    p.y = ny;
  }
}

function free(p: Player, x: number, y: number): boolean {
  const r = 0.3;
  const corners: Array<[number, number]> = [
    [x - r, y - r],
    [x + r, y - r],
    [x - r, y + r],
    [x + r, y + r],
  ];
  return corners.every(([cx, cy]) => !blocked(p, Math.floor(cx), Math.floor(cy)));
}

let gridRef: Cell[][] = [];

function blocked(p: Player, x: number, y: number): boolean {
  if (x < 0 || y < 0 || x >= W || y >= H) return true;
  const t = gridRef[y][x];
  if (t === 'wall' || t === 'crate') return true;
  if (t === 'bomb' && !p.pass.has(`${x},${y}`)) return true;
  return false;
}

function overlaps(p: Player, x: number, y: number): boolean {
  return Math.abs(p.x - (x + 0.5)) < 0.7 && Math.abs(p.y - (y + 0.5)) < 0.7;
}

function pickup(p: Player) {
  const x = Math.floor(p.x);
  const y = Math.floor(p.y);
  const t = gridRef[y]?.[x];
  if (t === 'bombup') {
    p.cap = Math.min(6, p.cap + 1);
    gridRef[y][x] = 'empty';
  } else if (t === 'flameup') {
    p.strength = Math.min(5, p.strength + 1);
    gridRef[y][x] = 'empty';
  }
}

function placed(bombs: Bomb[], owner: number): number {
  return bombs.filter((b) => !b.gone && b.owner === owner).length;
}

function drop(p: Player, bombs: Bomb[], grid: Cell[][]) {
  gridRef = grid;
  if (!p.alive || placed(bombs, p.color) >= p.cap) return;
  const x = Math.floor(p.x);
  const y = Math.floor(p.y);
  if (grid[y][x] !== 'empty') return;
  grid[y][x] = 'bomb';
  p.pass.add(`${x},${y}`);
  bombs.push({ x, y, fuse: FUSE, strength: p.strength, owner: p.color, gone: false });
}

function blast(b: Bomb, grid: Cell[][], bombs: Bomb[], flames: Flame[]) {
  if (b.gone) return;
  b.gone = true;
  if (grid[b.y][b.x] === 'bomb') grid[b.y][b.x] = 'empty';
  flames.push({ x: b.x, y: b.y, life: FLAME });
  const dirs: Array<[number, number]> = [
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
  ];
  for (const [dx, dy] of dirs) {
    for (let i = 1; i <= b.strength; i++) {
      const x = b.x + dx * i;
      const y = b.y + dy * i;
      if (x < 0 || y < 0 || x >= W || y >= H) break;
      const t = grid[y][x];
      if (t === 'wall') break;
      flames.push({ x, y, life: FLAME });
      if (t === 'crate') {
        grid[y][x] = Math.random() < 0.22 ? (Math.random() < 0.5 ? 'bombup' : 'flameup') : 'empty';
        break;
      }
      if (t === 'bombup' || t === 'flameup') grid[y][x] = 'empty';
      if (t === 'bomb') {
        const other = bombs.find((c) => !c.gone && c.x === x && c.y === y);
        if (other) blast(other, grid, bombs, flames);
        break;
      }
    }
  }
}

function burn(players: Player[], flames: Flame[]) {
  for (const p of players) {
    if (!p.alive) continue;
    const x = Math.floor(p.x);
    const y = Math.floor(p.y);
    if (flames.some((f) => f.life > 0 && f.x === x && f.y === y)) p.alive = false;
  }
}

function winner(players: Player[]): string {
  const left = players.filter((p) => p.alive);
  if (left.length === 1 && players.some((p) => !p.alive)) return `Player ${left[0].color}`;
  if (left.length === 0) return 'Draw';
  return '';
}

function sprite(
  ctx: CanvasRenderingContext2D,
  atlas: Map<string, Frame>,
  name: string,
  dx: number,
  dy: number,
  dw: number,
  dh: number,
  flip: boolean,
) {
  const f = atlas.get(name);
  if (!f) {
    ctx.fillStyle = '#888';
    ctx.fillRect(dx, dy, dw, dh);
    return;
  }
  ctx.save();
  ctx.translate(dx + (flip ? dw : 0), dy);
  if (flip) ctx.scale(-1, 1);
  if (f.rot) {
    ctx.translate(dw, 0);
    ctx.rotate(Math.PI / 2);
    ctx.drawImage(f.img, f.x, f.y, f.h, f.w, 0, 0, dh, dw);
  } else {
    ctx.drawImage(f.img, f.x, f.y, f.w, f.h, 0, 0, dw, dh);
  }
  ctx.restore();
}
