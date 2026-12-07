import './style.css';
import { mountBim, type BimHandle } from './bim';
import init, {
  VirtualCPU,
  init_emulator,
  get_cycle_count,
  wasm_memory,
  send_touch_event,
  send_key_event,
  get_cpu_state,
  step_cpu,
  run_batch,
  load_demo_program,
  load_custom_hex,
  load_rom,
  boot_linux_kernel,
  get_cp15_midr,
  get_vram_ptr,
  get_vram_len,
  get_audio_ctrl,
  get_audio_freq,
  load_apk,
  launch_apk,
  run_dalvik_batch,
  get_dalvik_logs,
  get_apk_info,
  dalvik_touch,
  apk_ui,
  apk_click,
  apk_input,
  apk_back,
  apk_dialog,
  apk_asset,
  apk_files,
} from '../pkg/nekodroid.js';

const MAX_UPLOAD_BYTES = 512 * 1024 * 1024;

// ── Web Audio API state ────────────────────────────────────────────────
let audioCtx: AudioContext | null = null;
let oscillator: OscillatorNode | null = null;
let gainNode: GainNode | null = null;
let isAudioInitialized = false;
const WAVEFORMS: OscillatorType[] = ['square', 'sine', 'sawtooth', 'triangle'];

let pendingKernel: Uint8Array | null = null;
let pendingInitrd: Uint8Array = new Uint8Array(); // Empty by default

// ── Types ──────────────────────────────────────────────────────────────
type RenderMode = 'noise' | 'gradient' | 'plasma' | 'vram';

type ViewNode = {
  h: number;
  k: string;
  text?: string;
  hint?: string;
  tc?: string;
  ts?: number;
  st?: number;
  bg?: string;
  bgimg?: string;
  rad?: number;
  stroke?: [number, string];
  img?: string;
  v?: number;
  g?: number;
  w: number;
  ht: number;
  wt?: number;
  p?: number[];
  m?: number[];
  vis?: number;
  dis?: number;
  ck?: number;
  click?: number;
  pw?: number;
  prog?: number;
  max?: number;
  alpha?: number;
  el?: number;
  url?: string;
  html?: string;
  c?: ViewNode[];
};

type ApkUi = {
  error?: string;
  package?: string;
  label?: string;
  title?: string;
  stack?: number;
  root: ViewNode | null;
  toasts?: string[];
  dialogs?: { obj: number; title: string; message: string; buttons: { which: number; label: string }[]; items: string[]; view: ViewNode | null }[];
};

// ── Build the UI ───────────────────────────────────────────────────────
const app = document.querySelector<HTMLDivElement>('#app')!;

app.innerHTML = `
  <div class="container">
    <header class="header">
      <div class="logo-glow"></div>
      <h1>🐱 nekodroid</h1>
      <p class="subtitle">Wasm ARM emulator + constrained APK/DEX HLE</p>
    </header>

    <div class="status-panel">
      <div class="status-indicator" id="status-indicator">
        <span class="dot"></span>
        <span id="status-text">Initializing Wasm module...</span>
      </div>
    </div>

    <div class="canvas-wrapper" id="canvas-wrapper"></div>

    <div class="controls">
      <button id="btn-noise" class="active">
        <span class="btn-icon" aria-hidden="true">📺</span>
        Noise
      </button>
      <button id="btn-gradient">
        <span class="btn-icon" aria-hidden="true">🌈</span>
        Gradient
      </button>
      <button id="btn-plasma">
        <span class="btn-icon" aria-hidden="true">🔮</span>
        Plasma
      </button>
      <button id="btn-vram">
        <span class="btn-icon" aria-hidden="true">🖥️</span>
        VRAM
      </button>
      <button id="btn-pause">
        <span class="btn-icon" aria-hidden="true">⏸️</span>
        Pause
      </button>
    </div>

    <div class="output-panel">
      <div class="metrics">
        <div class="metric">
          <span class="metric-label">FPS</span>
          <span class="metric-value" id="fps-display">0</span>
        </div>
        <div class="metric">
          <span class="metric-label">Frames</span>
          <span class="metric-value" id="frame-count">0</span>
        </div>
        <div class="metric">
          <span class="metric-label">CPU Cycles</span>
          <span class="metric-value" id="cycle-count">0</span>
        </div>
        <div class="metric">
          <span class="metric-label">Mode</span>
          <span class="metric-value" id="mode-display">noise</span>
        </div>
      </div>
      <div class="console-log" id="console-log">
        <div class="log-entry log-system">Awaiting Wasm initialization...</div>
      </div>
    </div>

    <div class="debug-panel" id="debug-panel">
      <div class="debug-header">
        <h2>🔧 ARMv7 CPU Debug</h2>
        <div class="debug-controls">
          <button id="btn-load-demo" class="debug-btn">
            <span class="btn-icon" aria-hidden="true">📦</span> Load Demo
          </button>
          <button id="btn-load-uart" class="debug-btn" style="background: linear-gradient(135deg, #1a5a2a, #2d8a4e); border-color: #3dbb6e;">
            <span class="btn-icon" aria-hidden="true">📟</span> Hello UART
          </button>
          <button id="btn-step" class="debug-btn">
            <span class="btn-icon" aria-hidden="true">⏭️</span> Step
          </button>
          <button id="btn-run10" class="debug-btn">
            <span class="btn-icon" aria-hidden="true">⏩</span> Run 10
          </button>
          <button id="btn-run" class="debug-btn" style="background: linear-gradient(135deg, #065f46, #059669); border-color: #10b981;">
            <span class="btn-icon" aria-hidden="true">▶️</span> Run
          </button>
        </div>
      </div>
      <div class="register-grid" id="register-grid"></div>
      <div class="flags-row" id="flags-row">
        <span class="flag" id="flag-n">N</span>
        <span class="flag" id="flag-z">Z</span>
        <span class="flag" id="flag-c">C</span>
        <span class="flag" id="flag-v">V</span>
        <span class="flag flag-mode" id="flag-t">ARM</span>
      </div>
      <div class="disasm-panel" id="disasm-panel">
        <div class="disasm-header">DISASSEMBLY</div>
        <div class="disasm-lines" id="disasm-lines"></div>
      </div>
      <div class="hex-upload-panel">
        <label for="hex-input" class="hex-upload-header" style="display: block;">CUSTOM PROGRAM</label>
        <textarea id="hex-input" class="hex-input" rows="4"
          placeholder="Paste ARM hex: e3a00005 e3a0100a e0802001"></textarea>
        <button id="btn-upload-hex" class="debug-btn hex-upload-btn">
          <span class="btn-icon" aria-hidden="true">⬆️</span> Upload to RAM
        </button>
        <div class="rom-upload-header" style="margin-top: 10px; font-family: var(--font-mono); font-size: 0.55rem; color: var(--text-muted); letter-spacing: 0.15em;">LOAD COMPILED ROM (.bin)</div>
        <input type="file" id="rom-file-input" accept=".bin" style="display: none;" />
        <button id="btn-upload-rom" class="debug-btn hex-upload-btn" style="background: linear-gradient(135deg, #4c1d95, #7c3aed); border-color: #a855f7;">
          <span class="btn-icon" aria-hidden="true">💿</span> Select & Load .bin
        </button>
        <div class="linux-upload-section" style="margin-top: 15px; padding: 10px; border: 1px dashed var(--border-color);">
          <label for="kernel-input" style="display: block; font-family: var(--font-mono); font-size: 0.65rem; color: var(--text-muted); margin-bottom: 5px;">LINUX KERNEL (.zImage)</label>
          <input type="file" id="kernel-input" accept=".zImage,Image" />

          <label for="initrd-input" style="display: block; font-family: var(--font-mono); font-size: 0.65rem; color: var(--text-muted); margin-top: 10px; margin-bottom: 5px;">INITRAMFS (.cpio.gz)</label>
          <input type="file" id="initrd-input" accept=".cpio.gz,.cpio" />

          <button id="btn-boot-linux" class="debug-btn hex-upload-btn" style="width: 100%; margin-top: 15px; background: linear-gradient(135deg, #059669, #10b981); border-color: #34d399;">
            <span class="btn-icon" aria-hidden="true">🐧</span> BOOT LINUX
          </button>
        </div>
        <div class="apk-upload-section" style="margin-top: 15px; padding: 10px; border: 1px dashed var(--border-color);">
          <div style="font-family: var(--font-mono); font-size: 0.65rem; color: var(--text-muted); margin-bottom: 5px;">APK PLAYER</div>
          <input type="file" id="apk-file-input" accept=".apk" style="display: none;" />
          <button id="btn-upload-apk" class="debug-btn hex-upload-btn" style="background: linear-gradient(135deg, #9a3412, #ea580c); border-color: #fb923c;">
            <span class="btn-icon" aria-hidden="true">📦</span> Load APK
          </button>
          <button id="btn-run-apk" class="debug-btn hex-upload-btn" style="margin-top: 8px; background: linear-gradient(135deg, #1e3a8a, #2563eb); border-color: #60a5fa;">
            <span class="btn-icon" aria-hidden="true">▶️</span> Run APK (HLE)
          </button>
          <pre id="apk-logcat" style="margin-top: 8px; max-height: 120px; overflow: auto; font-size: 0.65rem; white-space: pre-wrap;"></pre>
        </div>
      </div>
    </div>

    <footer class="footer">
      <p>Rust → wasm-bindgen → Wasm Memory → TypeScript → Canvas (ImageData)</p>
    </footer>
  </div>
`;

// ── Move the canvas into our wrapper ───────────────────────────────────
const canvas = document.getElementById('screen') as HTMLCanvasElement;
const canvasWrapper = document.getElementById('canvas-wrapper')!;
canvasWrapper.appendChild(canvas);

const apkStage = document.createElement('div');
apkStage.id = 'apk-stage';
apkStage.hidden = true;
apkStage.innerHTML = `
  <div class="apk-phone">
    <div class="apk-top">
      <button id="apk-back" type="button">Back</button>
      <div id="apk-title"></div>
    </div>
    <div id="apk-body"></div>
  </div>`;
canvasWrapper.appendChild(apkStage);

// ── DOM refs ───────────────────────────────────────────────────────────
const btnNoise = document.getElementById('btn-noise') as HTMLButtonElement;
const btnGradient = document.getElementById('btn-gradient') as HTMLButtonElement;
const btnPlasma = document.getElementById('btn-plasma') as HTMLButtonElement;
const btnVram = document.getElementById('btn-vram') as HTMLButtonElement;
const btnPause = document.getElementById('btn-pause') as HTMLButtonElement;
const fpsDisplay = document.getElementById('fps-display')!;
const frameCountEl = document.getElementById('frame-count')!;
const cycleCountEl = document.getElementById('cycle-count')!;
const modeDisplay = document.getElementById('mode-display')!;
const consoleLog = document.getElementById('console-log')!;
const statusText = document.getElementById('status-text')!;
const statusIndicator = document.getElementById('status-indicator')!;

// ── Helpers ────────────────────────────────────────────────────────────
function addLog(message: string, type: 'info' | 'success' | 'system' = 'info') {
  const entry = document.createElement('div');
  entry.className = `log-entry log-${type}`;
  const ts = new Date().toLocaleTimeString('en-US', { hour12: false });
  entry.textContent = `[${ts}] ${message}`;
  consoleLog.appendChild(entry);
  consoleLog.scrollTop = consoleLog.scrollHeight;
  // Keep log size manageable
  while (consoleLog.children.length > 100) {
    consoleLog.removeChild(consoleLog.firstChild!);
  }
}

let nekoCookie = "";

function rememberCookie(xhr: XMLHttpRequest) {
  const set = xhr.getResponseHeader("x-neko-set-cookie");
  if (set) nekoCookie = set;
}

(globalThis as { __nekoSyncGet?: (url: string) => string }).__nekoSyncGet = (url: string): string => {
  try {
    const xhr = new XMLHttpRequest();
    xhr.open("GET", `/__neko_net?u=${encodeURIComponent(url)}`, false);
    if (nekoCookie) xhr.setRequestHeader("x-neko-cookie", nekoCookie);
    xhr.send();
    rememberCookie(xhr);
    if (xhr.status < 200 || xhr.status >= 300) return "";
    return xhr.responseText ?? "";
  } catch {
    return "";
  }
};

(globalThis as { __nekoSyncPost?: (url: string, body: string, contentType: string) => string }).__nekoSyncPost = (
  url: string,
  body: string,
  contentType: string,
): string => {
  try {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/__neko_net?u=${encodeURIComponent(url)}`, false);
    xhr.setRequestHeader("content-type", contentType || "application/json");
    if (nekoCookie) xhr.setRequestHeader("x-neko-cookie", nekoCookie);
    xhr.send(body);
    rememberCookie(xhr);
    return xhr.responseText ?? "";
  } catch {
    return "";
  }
};

// ── Main ───────────────────────────────────────────────────────────────
async function main() {
  try {
    // Initialize Wasm
    await init();
    init_emulator(128); // RAM in MB — increase for larger apps (e.g. 512, 1024)

    // Create VirtualCPU with framebuffer
    const cpu = new VirtualCPU();
    const ctx = canvas.getContext('2d')!;
    const screenWidth = cpu.width();
    const screenHeight = cpu.height();

    statusText.textContent = `Wasm loaded ✓ — Framebuffer ${screenWidth}×${screenHeight}`;
    statusIndicator.classList.add('online');
    addLog(`VirtualCPU created: ${screenWidth}×${screenHeight} RGBA framebuffer (${cpu.framebuffer_len()} bytes)`, 'success');

    // ── Render state ──────────────────────────────────────────────
    let mode: RenderMode = 'noise';
    let paused = false;
    let running = false;  // Continuous CPU execution mode
    const BATCH_SIZE = 1_000_000; // Higher throughput helps Linux decompression/boot progress
    let frameNumber = 0;
    let lastTime = performance.now();
    let fpsFrames = 0;
    let fpsAccum = 0;
    let linuxBootWatchActive = false;
    let linuxBootStartMs = 0;
    let linuxLastProbeMs = 0;
    let linuxLastHeartbeatLogMs = 0;
    let linuxLastPc: number | null = null;
    let linuxLastInstr = '';
    let linuxSamePcCount = 0;
    let linuxWarned15s = false;

    // ── Render loop ───────────────────────────────────────────────
    function renderFrame(now: number) {
      if (!paused) {
        // Compute FPS
        const dt = now - lastTime;
        lastTime = now;
        fpsAccum += dt;
        fpsFrames++;
        if (fpsAccum >= 500) {
          const fps = Math.round((fpsFrames / fpsAccum) * 1000);
          fpsDisplay.textContent = fps.toString();
          fpsFrames = 0;
          fpsAccum = 0;
        }

        // Tell the Wasm side to render into its framebuffer
        switch (mode) {
          case 'noise':
            cpu.render_noise();
            break;
          case 'gradient':
            cpu.render_gradient(frameNumber);
            break;
          case 'plasma':
            cpu.render_plasma(frameNumber * 0.03);
            break;
          case 'vram':
            // VRAM mode: no render call needed — CPU writes directly to VRAM
            break;
        }

        // If running continuously, execute a batch of CPU instructions
        // Timer ticks every TIMER_INTERVAL instructions inside the batch
        // to prevent VSYNC-wait loops from burning the entire budget
        if (running) {
          const TIMER_INTERVAL = BATCH_SIZE; // 1 tick per frame → snake frame_skip=4 → 15 moves/sec
          const executed = run_batch(BATCH_SIZE, TIMER_INTERVAL);

          if (linuxBootWatchActive && now - linuxLastProbeMs >= 1000) {
            linuxLastProbeMs = now;
            try {
              const state = JSON.parse(get_cpu_state());
              const pc = (state.regs?.[15] ?? 0) >>> 0;

              if (linuxLastPc === pc) {
                linuxSamePcCount++;
              } else {
                linuxSamePcCount = 0;
              }
              linuxLastPc = pc;

              if (now - linuxLastHeartbeatLogMs >= 5000) {
                linuxLastHeartbeatLogMs = now;
                const instr = (state.disasm?.[0] ?? '').toString();
                linuxLastInstr = instr;
                const modeLabel = state.t ? 'Thumb' : 'ARM';
                addLog(`🐧 Boot heartbeat: PC=0x${pc.toString(16).toUpperCase().padStart(8, '0')}, mode=${modeLabel}, cycles=${get_cycle_count()}, instr=${instr}`, 'info');
              }

              if (!linuxWarned15s && now - linuxBootStartMs >= 30000 && linuxSamePcCount >= 10) {
                linuxWarned15s = true;
                addLog('⚠️ No Linux output yet; boot is still executing. If this persists with a stable PC, it is likely an unimplemented path.', 'system');
              }

              if (linuxSamePcCount >= 10) {
                addLog(`⚠️ Boot appears stalled at PC=0x${pc.toString(16).toUpperCase().padStart(8, '0')} (${linuxLastInstr})`, 'system');
                linuxBootWatchActive = false;
              }
            } catch (_) {
              // ignore transient parse errors
            }
          }

          if (executed < BATCH_SIZE) {
            // CPU halted before finishing the batch
            running = false;
            linuxBootWatchActive = false;
            const btnRun = document.getElementById('btn-run')!;
            btnRun.querySelector('.btn-icon')!.textContent = '▶️';
            btnRun.childNodes[1].textContent = ' Run';
            (btnRun as HTMLButtonElement).style.background = 'linear-gradient(135deg, #065f46, #059669)';
            (btnRun as HTMLButtonElement).style.borderColor = '#10b981';
            addLog(`CPU halted after ${get_cycle_count()} cycles`, 'success');
            updateDebugPanel();
          }
        }

        // Process deferred touch release AFTER batch (ensures CPU sees touch for ≥1 full frame)
        if (pendingRelease) {
          send_touch_event(pendingRelease.x, pendingRelease.y, false);
          dalvik_touch(pendingRelease.x, pendingRelease.y, false);
          addLog(`Touch UP at (${pendingRelease.x}, ${pendingRelease.y})`);
          pendingRelease = null;
        }
        // Process deferred key release AFTER batch (ensures CPU sees key for \u22651 full frame)
        if (pendingKeyRelease !== null) {
          send_key_event(pendingKeyRelease, false);
          pendingKeyRelease = null;
        }
        // ── Audio sync: read CPU audio registers → Web Audio API ────
        if (isAudioInitialized && oscillator && audioCtx) {
          const ctrl = get_audio_ctrl();
          const freq = get_audio_freq();

          const enabled = (ctrl & 1) === 1;
          const waveType = (ctrl >> 1) & 3;

          if (enabled) {
            if (audioCtx.state === 'suspended') audioCtx.resume();
            oscillator.type = WAVEFORMS[waveType];
            // Smoothly transition frequency to avoid audio popping
            oscillator.frequency.setTargetAtTime(freq, audioCtx.currentTime, 0.015);
          } else {
            if (audioCtx.state === 'running') audioCtx.suspend();
          }
        }

        frameNumber++;

        // ── Read Wasm memory directly via the pointer ─────────
        const mem = wasm_memory() as WebAssembly.Memory;
        let ptr: number;
        let len: number;

        if (mode === 'vram') {
          // Read from CPU's VRAM (written by ARM programs)
          ptr = get_vram_ptr();
          len = get_vram_len();
        } else {
          // Read from VirtualCPU's demo framebuffer
          ptr = cpu.framebuffer_ptr();
          len = cpu.framebuffer_len();
        }

        const wasmMemory = new Uint8ClampedArray(
          mem.buffer,
          ptr,
          len
        );

        // Create ImageData from the Wasm framebuffer and draw to canvas
        const imageData = new ImageData(wasmMemory, screenWidth, screenHeight);
        ctx.putImageData(imageData, 0, 0);

        // Update metrics (throttled to avoid layout thrashing)
        if (frameNumber % 10 === 0) {
          frameCountEl.textContent = frameNumber.toString();
          cycleCountEl.textContent = get_cycle_count().toString();
        }
      }

      requestAnimationFrame(renderFrame);
    }

    requestAnimationFrame(renderFrame);
    addLog('Render loop started at 60 FPS target', 'success');

    // ── Mode buttons ──────────────────────────────────────────────
    const modeButtons = [btnNoise, btnGradient, btnPlasma, btnVram];

    function setMode(newMode: RenderMode, btn: HTMLButtonElement) {
      mode = newMode;
      modeDisplay.textContent = newMode;
      modeButtons.forEach(b => b.classList.remove('active'));
      btn.classList.add('active');
      addLog(`Render mode → ${newMode}`);
    }

    btnNoise.addEventListener('click', () => setMode('noise', btnNoise));
    btnGradient.addEventListener('click', () => setMode('gradient', btnGradient));
    btnPlasma.addEventListener('click', () => setMode('plasma', btnPlasma));
    btnVram.addEventListener('click', () => setMode('vram', btnVram));

    btnPause.addEventListener('click', () => {
      paused = !paused;
      btnPause.querySelector('.btn-icon')!.textContent = paused ? '▶️' : '⏸️';
      btnPause.lastChild!.textContent = paused ? ' Resume' : ' Pause';
      addLog(paused ? 'Rendering paused' : 'Rendering resumed');
    });

    // ── Input event pipeline ──────────────────────────────────────────
    // Translate browser CSS pixel coordinates → framebuffer pixel coordinates
    function canvasCoords(e: MouseEvent): [number, number] {
      const rect = canvas.getBoundingClientRect();
      const scaleX = screenWidth / rect.width;
      const scaleY = screenHeight / rect.height;
      const x = Math.floor((e.clientX - rect.left) * scaleX);
      const y = Math.floor((e.clientY - rect.top) * scaleY);
      return [x, y];
    }

    let isMouseDown = false;
    let pendingRelease: { x: number; y: number } | null = null;

    // ── Audio initialization (requires user gesture) ───────────────
    function initAudio() {
      if (isAudioInitialized) return;
      audioCtx = new (window.AudioContext || (window as any).webkitAudioContext)();
      gainNode = audioCtx.createGain();
      gainNode.gain.value = 0.1; // Keep volume reasonable
      gainNode.connect(audioCtx.destination);

      oscillator = audioCtx.createOscillator();
      oscillator.connect(gainNode);
      oscillator.start();
      isAudioInitialized = true;
      addLog('🔊 Web Audio initialized', 'success');
    }
    canvas.addEventListener('mousedown', initAudio, { once: true });

    canvas.addEventListener('mousedown', (e) => {
      pendingRelease = null; // cancel any pending release
      isMouseDown = true;
      const [x, y] = canvasCoords(e);
      send_touch_event(x, y, true);
      dalvik_touch(x, y, true);
      addLog(`Touch DOWN at (${x}, ${y})`);
    });

    canvas.addEventListener('mousemove', (e) => {
      if (!isMouseDown) return;
      const [x, y] = canvasCoords(e);
      send_touch_event(x, y, true);
      dalvik_touch(x, y, true);
    });

    canvas.addEventListener('mouseup', (e) => {
      isMouseDown = false;
      const [x, y] = canvasCoords(e);
      // Defer release to next frame so CPU sees touch_down=true for ≥1 frame
      pendingRelease = { x, y };
    });

    canvas.addEventListener('mouseleave', () => {
      if (isMouseDown) {
        isMouseDown = false;
        pendingRelease = { x: -1, y: -1 };
      }
    });

    // Keyboard input — listen on document so it works without canvas focus
    const KEY_CODE_MAP: Record<string, number> = {
      ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39,
      KeyW: 38, KeyS: 40, KeyA: 37, KeyD: 39,
      Space: 32, Enter: 13, Escape: 27,
    };
    let pendingKeyRelease: number | null = null;
    document.addEventListener('keydown', (e) => {
      const code = KEY_CODE_MAP[e.code] ?? e.keyCode;
      if (code >= 37 && code <= 40) e.preventDefault(); // prevent page scroll on arrows
      pendingKeyRelease = null; // cancel any pending release
      send_key_event(code, true);
      addLog(`\u2328\ufe0f Key DOWN: ${e.code} \u2192 ${code}`);
    });
    document.addEventListener('keyup', (e) => {
      const code = KEY_CODE_MAP[e.code] ?? e.keyCode;
      // Defer release to after batch so CPU sees the key for \u22651 full frame
      pendingKeyRelease = code;
    });

    addLog('Input pipeline active: mouse + keyboard → Wasm', 'success');

    // ── Debug panel ─────────────────────────────────────────────────
    const registerGrid = document.getElementById('register-grid')!;
    const regNames = [
      'R0', 'R1', 'R2', 'R3', 'R4', 'R5', 'R6', 'R7',
      'R8', 'R9', 'R10', 'R11', 'R12', 'SP', 'LR', 'PC',
    ];

    // Build register cells
    registerGrid.innerHTML = regNames.map((name, i) =>
      `<div class="reg-cell" id="reg-${i}">
        <span class="reg-name">${name}</span>
        <span class="reg-value" id="reg-val-${i}">00000000</span>
      </div>`
    ).join('');

    const flagN = document.getElementById('flag-n')!;
    const flagZ = document.getElementById('flag-z')!;
    const flagC = document.getElementById('flag-c')!;
    const flagV = document.getElementById('flag-v')!;
    const flagT = document.getElementById('flag-t')!;

    function updateDebugPanel() {
      try {
        const state = JSON.parse(get_cpu_state());
        if (state.error) return;

        // Update register values
        for (let i = 0; i < 16; i++) {
          const el = document.getElementById(`reg-val-${i}`)!;
          const val = state.regs[i] >>> 0; // unsigned
          const hex = val.toString(16).toUpperCase().padStart(8, '0');
          const prevHex = el.textContent;
          el.textContent = hex;
          // Flash changed registers
          if (prevHex !== hex) {
            el.classList.add('reg-changed');
            setTimeout(() => el.classList.remove('reg-changed'), 300);
          }
        }

        // Update flags
        flagN.classList.toggle('flag-set', state.n);
        flagZ.classList.toggle('flag-set', state.z);
        flagC.classList.toggle('flag-set', state.c);
        flagV.classList.toggle('flag-set', state.v);
        flagT.textContent = state.t ? 'THUMB' : 'ARM';
        flagT.classList.toggle('flag-set', state.t);

        // Update disassembly
        const disasmEl = document.getElementById('disasm-lines')!;
        if (state.disasm && state.disasm.length > 0) {
          disasmEl.innerHTML = state.disasm.map((line: string, i: number) =>
            `<div class="disasm-line${i === 0 ? ' disasm-current' : ''}">${line}</div>`
          ).join('');
        }
      } catch (_) { /* ignore parse errors during init */ }
    }

    // Update debug panel at 5 Hz (200ms) to avoid performance impact
    setInterval(updateDebugPanel, 200);
    updateDebugPanel(); // initial render

    // ── Debug buttons ─────────────────────────────────────────────────
    document.getElementById('btn-load-demo')!.addEventListener('click', () => {
      load_demo_program();
      updateDebugPanel();
      addLog('Demo program loaded — click Step to execute', 'success');
    });

    // ── Hello UART Demo ─────────────────────────────────────────────────
    // Hand-assembled ARM program:
    //   0x8000: MOV R1, #0x10000000    ; UART TX base
    //   0x8004: ADD R2, PC, #0x18      ; R2 → string at 0x8020 (PC+4+0x18)
    //   0x8008: LDRB R0, [R2], #1      ; loop: load byte, post-increment
    //   0x800C: CMP R0, #0             ; null terminator?
    //   0x8010: BEQ halt (0x801C)      ; if null → halt
    //   0x8014: STRB R0, [R1]          ; write byte to UART TX
    //   0x8018: B loop (0x8008)         ; next byte
    //   0x801C: B . (halt)             ; infinite loop
    //   0x8020: "Hello World!\n\0"     ; ASCII data (padded to 4-byte boundary)
    const HELLO_UART_HEX = [
      'E3A01201',  // MOV R1, #0x10000000
      'E28F2018',  // ADD R2, PC, #0x18 (points to 0x8020)
      'E4D20001',  // LDRB R0, [R2], #1
      'E3500000',  // CMP R0, #0
      '0A000001',  // BEQ +2 (to 0x801C)
      'E5C10000',  // STRB R0, [R1]
      'EAFFFFFA',  // B -6 (to 0x8008)
      'EAFFFFFE',  // B . (halt)
      '6C6C6548',  // "Hell" (LE)
      '6F57206F',  // "o Wo" (LE)
      '21646C72',  // "rld!" (LE)
      '0000000A',  // "\n\0\0\0" (LE)
    ].join(' ');

    document.getElementById('btn-load-uart')!.addEventListener('click', () => {
      const ok = load_custom_hex(HELLO_UART_HEX);
      if (ok) {
        updateDebugPanel();
        addLog('🐱 Hello UART demo loaded at 0x8000 — press Run 10 to see it print!', 'success');
        addLog('Program writes "Hello World!" to UART TX (0x10000000)', 'info');
      } else {
        addLog('Failed to load UART demo', 'system');
      }
    });

    document.getElementById('btn-step')!.addEventListener('click', () => {
      const ran = step_cpu();
      updateDebugPanel();
      if (ran) {
        addLog('CPU stepped 1 instruction');
      } else {
        addLog('CPU halted — no instruction executed', 'system');
      }
    });

    document.getElementById('btn-run10')!.addEventListener('click', () => {
      let count = 0;
      for (let i = 0; i < 10; i++) {
        if (step_cpu()) count++;
        else break;
      }
      updateDebugPanel();
      addLog(`CPU stepped ${count} instructions`);
    });

    // ── Run/Stop toggle ─────────────────────────────────────────────
    const btnRun = document.getElementById('btn-run')!;
    btnRun.addEventListener('click', () => {
      running = !running;
      if (running) {
        btnRun.querySelector('.btn-icon')!.textContent = '⏹️';
        btnRun.childNodes[1].textContent = ' Stop';
        (btnRun as HTMLButtonElement).style.background = 'linear-gradient(135deg, #7f1d1d, #dc2626)';
        (btnRun as HTMLButtonElement).style.borderColor = '#ef4444';
        addLog(`CPU running (${BATCH_SIZE.toLocaleString()} instructions/frame)...`, 'success');
      } else {
        linuxBootWatchActive = false;
        btnRun.querySelector('.btn-icon')!.textContent = '▶️';
        btnRun.childNodes[1].textContent = ' Run';
        (btnRun as HTMLButtonElement).style.background = 'linear-gradient(135deg, #065f46, #059669)';
        (btnRun as HTMLButtonElement).style.borderColor = '#10b981';
        addLog(`CPU stopped at cycle ${get_cycle_count()}`);
        updateDebugPanel();
      }
    });

    addLog('Debug panel active', 'success');

    // ── Hex upload ──────────────────────────────────────────────────
    document.getElementById('btn-upload-hex')!.addEventListener('click', () => {
      const textarea = document.getElementById('hex-input') as HTMLTextAreaElement;
      const hex = textarea.value.trim();
      if (!hex) {
        addLog('No hex input provided', 'system');
        return;
      }
      const ok = load_custom_hex(hex);
      if (ok) {
        updateDebugPanel();
        addLog('Custom program uploaded — click Step to execute', 'success');
      } else {
        addLog('Failed to parse hex input', 'system');
      }
    });

    // ── ROM file upload ─────────────────────────────────────────────
    const romFileInput = document.getElementById('rom-file-input') as HTMLInputElement;
    document.getElementById('btn-upload-rom')!.addEventListener('click', () => {
      romFileInput.click();
    });

    romFileInput.addEventListener('change', () => {
      const file = romFileInput.files?.[0];
      if (!file) return;
      const reader = new FileReader();
      reader.onload = () => {
        const buffer = reader.result as ArrayBuffer;
        const bytes = new Uint8Array(buffer);
        const ok = load_rom(bytes);
        if (ok) {
          // Auto-switch to VRAM render mode so CPU-drawn pixels are visible
          setMode('vram', btnVram);
          updateDebugPanel();
          addLog(`ROM loaded: ${file.name} (${bytes.length} bytes)`, 'success');
          addLog('Render mode auto-switched to VRAM — CPU can draw to 0x04000000', 'info');
        } else {
          addLog('Failed to load ROM — is the emulator initialized?', 'system');
        }
      };
      reader.readAsArrayBuffer(file);
      // Reset so the same file can be re-selected
      romFileInput.value = '';
    });

    // ── Linux kernel + initramfs staging and boot ───────────────────
    const kernelInput = document.getElementById('kernel-input') as HTMLInputElement;
    const initrdInput = document.getElementById('initrd-input') as HTMLInputElement;

    function readFileAsUint8Array(file: File): Promise<Uint8Array> {
      return new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(new Uint8Array(reader.result as ArrayBuffer));
        reader.onerror = () => reject(reader.error);
        reader.readAsArrayBuffer(file);
      });
    }

    kernelInput.addEventListener('change', () => {
      const file = kernelInput.files?.[0];
      if (!file) return;

      const reader = new FileReader();
      reader.onload = () => {
        const buffer = reader.result as ArrayBuffer;
        pendingKernel = new Uint8Array(buffer);
        addLog(`Kernel staged: ${file.name} (${pendingKernel.length} bytes)`, 'success');
      };
      reader.readAsArrayBuffer(file);
    });

    initrdInput.addEventListener('change', () => {
      const file = initrdInput.files?.[0];

      if (!file) {
        pendingInitrd = new Uint8Array();
        addLog('Initramfs cleared (empty)', 'info');
        return;
      }

      const reader = new FileReader();
      reader.onload = () => {
        const buffer = reader.result as ArrayBuffer;
        pendingInitrd = new Uint8Array(buffer);
        addLog(`Initramfs staged: ${file.name} (${pendingInitrd.length} bytes)`, 'success');
      };
      reader.readAsArrayBuffer(file);
    });

    document.getElementById('btn-boot-linux')!.addEventListener('click', async () => {
      // Fallback: if staged state is empty but a file is selected, read it now.
      if (!pendingKernel) {
        const selectedKernel = kernelInput.files?.[0];
        if (selectedKernel) {
          pendingKernel = await readFileAsUint8Array(selectedKernel);
          addLog(`Kernel staged: ${selectedKernel.name} (${pendingKernel.length} bytes)`, 'success');
        }
      }

      if (pendingInitrd.length === 0) {
        const selectedInitrd = initrdInput.files?.[0];
        if (selectedInitrd) {
          pendingInitrd = await readFileAsUint8Array(selectedInitrd);
          addLog(`Initramfs staged: ${selectedInitrd.name} (${pendingInitrd.length} bytes)`, 'success');
        }
      }

      if (!pendingKernel) {
        alert('Please select a kernel first!');
        return;
      }

      const ok = boot_linux_kernel(pendingKernel, pendingInitrd);
      if (ok) {
        setMode('vram', btnVram);
        updateDebugPanel();
        const midr = get_cp15_midr() >>> 0;
        linuxBootWatchActive = true;
        linuxBootStartMs = performance.now();
        linuxLastProbeMs = 0;
        linuxLastHeartbeatLogMs = 0;
        linuxLastPc = null;
        linuxLastInstr = '';
        linuxSamePcCount = 0;
        linuxWarned15s = false;
        addLog(`🐧 Linux boot prepared (kernel: ${pendingKernel.length} bytes, initramfs: ${pendingInitrd.length} bytes)`, 'success');
        addLog(`CP15 MIDR in runtime: 0x${midr.toString(16).toUpperCase().padStart(8, '0')}`, 'info');
        if (pendingInitrd.length > 0 && pendingInitrd.length < 1024) {
          addLog(`⚠️ Initramfs size (${pendingInitrd.length} bytes) looks unusually small; verify the selected .cpio/.cpio.gz file`, 'system');
        }
        addLog('ATAG boot state configured, jumping to kernel at 0x10000. Press Run to execute.', 'info');
      } else {
        addLog('Failed to boot Linux kernel — is the emulator initialized?', 'system');
      }
    });

    const apkInput = document.getElementById('apk-file-input') as HTMLInputElement;
    const apkLogcat = document.getElementById('apk-logcat')!;
    const apkBody = document.getElementById('apk-body')!;
    let bim: BimHandle | null = null;
    const syncBim = () => {
      let pkg = '';
      try {
        pkg = (JSON.parse(get_apk_info()) as { package?: string }).package ?? '';
      } catch {
        pkg = '';
      }
      if (pkg !== 'bim.app') {
        bim?.stop();
        bim = null;
        return;
      }
      if (bim && apkBody.querySelector('.bim-play')) return;
      bim?.stop();
      bim = mountBim(apkBody, (path) => apk_asset(path));
    };
    const apkTitle = document.getElementById('apk-title')!;
    const assetUrls = new Map<string, string>();
    let hostedHtml = '';
    let hostedPage = '';
    let webCacheReady: Promise<void> = Promise.resolve();

    const assetUrl = (path: string) => {
      const remote = path.startsWith("//") ? `https:${path}` : path;
      if (/^https?:\/\//i.test(remote)) return `/__neko_net?u=${encodeURIComponent(remote)}`;
      const hit = assetUrls.get(path);
      if (hit) return hit;
      const bytes = apk_asset(path);
      if (!bytes || bytes.length === 0) return '';
      const url = URL.createObjectURL(new Blob([bytes.slice()]));
      assetUrls.set(path, url);
      return url;
    };

    const mimeOf = (path: string) => {
      const ext = path.slice(path.lastIndexOf('.') + 1).toLowerCase();
      switch (ext) {
        case 'js':
          return 'text/javascript';
        case 'mjs':
          return 'text/javascript';
        case 'css':
          return 'text/css';
        case 'html':
          return 'text/html';
        case 'json':
        case 'map':
          return 'application/json';
        case 'png':
          return 'image/png';
        case 'jpg':
        case 'jpeg':
          return 'image/jpeg';
        case 'gif':
          return 'image/gif';
        case 'webp':
          return 'image/webp';
        case 'svg':
          return 'image/svg+xml';
        case 'ico':
          return 'image/x-icon';
        case 'woff':
          return 'font/woff';
        case 'woff2':
          return 'font/woff2';
        case 'ttf':
          return 'font/ttf';
        default:
          return 'application/octet-stream';
      }
    };

    const publishWeb = (fileMap: Map<string, Uint8Array>) => {
      webCacheReady = (async () => {
        if (!("serviceWorker" in navigator)) return;
        await navigator.serviceWorker.register("/neko-sw.js");
        await navigator.serviceWorker.ready;
        if (!navigator.serviceWorker.controller) {
          await new Promise<void>((resolve) => {
            const timer = window.setTimeout(resolve, 4000);
            navigator.serviceWorker.addEventListener("controllerchange", () => {
              window.clearTimeout(timer);
              resolve();
            }, { once: true });
          });
        }
        const cache = await caches.open("neko-apk");
        const keys = await cache.keys();
        await Promise.all(keys.map((key) => cache.delete(key)));
        const puts: Promise<void>[] = [];
        for (const [web, bytes] of fileMap) {
          if (web === "/" || web === "/index.html") continue;
          if (!/\.(m?js|css|json|woff2?|wasm|map)$/i.test(web)) continue;
          puts.push(cache.put(web, new Response(bytes.slice(), {
            headers: { "Content-Type": mimeOf(web), "Cache-Control": "no-store" },
          })).then(() => undefined));
        }
        await Promise.all(puts);
      })();
    };

    // Files inside the APK are blob URLs. A picture on another host stays a network request.
    // Script URLs stay as `/_next/...` so the app's loader can find them. The service
    // worker answers those paths with the file from the APK.
    const hostPage = (html: string) => {
      if (html === hostedHtml) return hostedPage;
      let names: string[] = [];
      try {
        names = JSON.parse(apk_files('assets/public/')) as string[];
      } catch {
        names = [];
      }
      const localHosts = ["localhost", "127.0.0.1", "capacitor.localhost"];
      try {
        const cfg = new TextDecoder().decode(apk_asset("assets/capacitor.config.json"));
        const host = cfg.match(/"hostname"\s*:\s*"([^"]+)"/)?.[1];
        if (host && !localHosts.includes(host)) localHosts.push(host);
      } catch {
        /* this APK has no Capacitor hostname */
      }
      const blobs = new Map<string, string>();
      const files = new Map<string, Uint8Array>();
      for (const zipPath of names) {
        if (!zipPath.startsWith('assets/public/') || zipPath.endsWith('/')) continue;
        const web = `/${zipPath.slice('assets/public/'.length)}`;
        const bytes = apk_asset(zipPath);
        if (!bytes || bytes.length === 0) continue;
        files.set(web, bytes);
      }
      publishWeb(files);
      const webPath = (raw: string) => {
        let path = raw.split('#')[0].split('?')[0].trim();
        if (!path || /^(?:blob:|data:|mailto:|javascript:)/i.test(path)) return '';
        if (path.startsWith('//')) path = `https:${path}`;
        if (/^[a-z][a-z0-9+.-]*:/i.test(path)) {
          try {
            const abs = new URL(path);
            if (abs.protocol !== 'http:' && abs.protocol !== 'https:') return '';
            const host = abs.hostname;
            if (host && !localHosts.includes(host)) return '';
            path = abs.pathname;
          } catch {
            return '';
          }
        }
        if (path.startsWith('./')) path = path.slice(2);
        if (!path.startsWith('/')) path = `/${path}`;
        try {
          path = decodeURIComponent(path);
        } catch {
          /* keep the raw path */
        }
        return path;
      };
      const store = (web: string, bytes: Uint8Array, type: string) => {
        const url = URL.createObjectURL(new Blob([bytes.slice()], { type }));
        assetUrls.set(`web:${web}`, url);
        blobs.set(web, url);
      };
      for (const [web, bytes] of files) {
        if (!web.endsWith('.css')) store(web, bytes, mimeOf(web));
      }
      const rewriteUrls = (text: string) =>
        text.replace(/url\((['"]?)([^)'"]+)\1\)/g, (full, quote: string, path: string) => {
          const hit = blobs.get(webPath(path));
          return hit ? `url(${quote}${hit}${quote})` : full;
        });
      for (const [web, bytes] of files) {
        if (!web.endsWith('.css')) continue;
        store(web, new TextEncoder().encode(rewriteUrls(new TextDecoder().decode(bytes))), 'text/css');
      }
      for (const [web, url] of [...blobs]) {
        if (!web.endsWith("/index.html")) continue;
        const dir = web.slice(0, -"index.html".length);
        blobs.set(dir, url);
        blobs.set(dir.length > 1 ? dir.slice(0, -1) : "/", url);
      }
      const mapJson = JSON.stringify(Object.fromEntries(blobs));
      const origin = JSON.stringify(window.location.origin);
      const localsJson = JSON.stringify(localHosts);
      const hook =
        `<script>window.__nekoAssets=${mapJson};(function(){var map=window.__nekoAssets;var origin=${origin};var locals=${localsJson};` +
        `function isLocal(h){if(!h)return true;for(var i=0;i<locals.length;i++)if(locals[i]===h)return true;return false}` +
        `function remap(u){if(typeof u!=="string"||!u)return u;if(u.indexOf("blob:")===0||u.indexOf("data:")===0)return u;` +
        `var raw=u.slice(0,2)==="//"?"https:"+u:u;var path=raw.split("#")[0],q=path.indexOf("?");var search=q>=0?path.slice(q):"";if(q>=0)path=path.slice(0,q);` +
        `if(/^[a-z][a-z0-9+.-]*:/i.test(path)){try{var abs=new URL(path);if(abs.protocol!=="http:"&&abs.protocol!=="https:")return u;` +
        `if(!isLocal(abs.hostname))return raw;path=abs.pathname;}catch(e){return u}}` +
        `if(path.slice(0,2)==="./")path=path.slice(2);if(path.charAt(0)!=="/")path="/"+path;` +
        `try{path=decodeURIComponent(path);}catch(e){}var hit=map[path];return hit?hit+search:u}` +
        `function remapSrcset(v){return String(v).split(",").map(function(part){var bits=part.trim().split(/\\s+/);if(bits[0])bits[0]=remap(bits[0]);return bits.join(" ");}).join(", ")}` +
        `function rewriteCss(v){return String(v).replace(/url\\((['"]?)([^)'"]+)\\1\\)/g,function(full,q,p){var n=remap(p);return n===p?full:"url("+q+n+q+")";})}` +
        `function hook(proto,prop,fn){var d=Object.getOwnPropertyDescriptor(proto,prop);if(!d||!d.set||!d.get)return;` +
        `Object.defineProperty(proto,prop,{configurable:true,get:d.get,set:function(v){d.set.call(this,(fn||remap)(String(v)));}});}` +
        `hook(HTMLImageElement.prototype,"src");hook(HTMLLinkElement.prototype,"href");hook(HTMLSourceElement.prototype,"src");` +
        `hook(HTMLImageElement.prototype,"srcset",remapSrcset);hook(HTMLSourceElement.prototype,"srcset",remapSrcset);` +
        `hook(CSSStyleDeclaration.prototype,"cssText",rewriteCss);` +
        `var sp=CSSStyleDeclaration.prototype.setProperty;CSSStyleDeclaration.prototype.setProperty=function(name,value,prio){if(typeof value==="string"&&/background|content|mask|border-image|list-style|cursor/.test(name))value=rewriteCss(value);return sp.call(this,name,value,prio);};` +
        `var sa=Element.prototype.setAttribute;Element.prototype.setAttribute=function(name,value){if(typeof value==="string"){var k=name.toLowerCase();if(k==="src"||k==="href"){var leaf=String(value).split("?")[0].split("#")[0];if(!/\\.m?js$/i.test(leaf)&&leaf.indexOf("/_next/")<0)value=remap(value);}else if(k==="srcset")value=remapSrcset(value);else if(k==="style")value=rewriteCss(value);}return sa.call(this,name,value);};` +
        `function remote(u){if(typeof u!=="string"||u.indexOf("blob:")===0||u.indexOf("data:")===0)return "";var x=u.slice(0,2)==="//"?"https:"+u:u;` +
        `if(!/^[a-z][a-z0-9+.-]*:/i.test(x))return "";try{var abs=new URL(x);if(abs.protocol!=="http:"&&abs.protocol!=="https:")return "";` +
        `if(isLocal(abs.hostname))return "";return abs.href;}catch(e){return ""}}` +
        `function proxied(u){var n=remote(u);return n?origin+"/__neko_net?u="+encodeURIComponent(n):""}` +
        `var of=window.fetch;window.fetch=function(input,init){var method="GET",url=input;` +
        `if(typeof input==="string"){url=remap(input);method=(init&&init.method)||"GET";}` +
        `else if(input&&input.url){url=remap(input.url);method=(init&&init.method)||input.method||"GET";}` +
        `var via=/^(GET|HEAD)$/i.test(method)?proxied(typeof url==="string"?url:""):"";` +
        `if(!via){if(typeof input==="string")input=url;else if(input&&input.url&&url!==input.url)input=new Request(url,input);return of.call(window,input,init);}` +
        `return of.call(window,via,init).then(function(res){if(res.headers.get("x-neko-net")==="1"&&res.status!==502)return res;return of.call(window,url,init);});};` +
        `var xo=XMLHttpRequest.prototype.open;XMLHttpRequest.prototype.open=function(){var args=[].slice.call(arguments);` +
        `if(typeof args[1]==="string"){args[1]=remap(args[1]);if(/^(GET|HEAD)$/i.test(String(args[0]||"GET"))){var via=proxied(args[1]);if(via)args[1]=via;}}return xo.apply(this,args);};})();</script>`;
      let out = html.replace(/\s(src|href)=("|')([^"']+)\2/g, (full, attr: string, quote: string, path: string) => {
        const web = webPath(path);
        if (web && /\.m?js$/i.test(web)) return ` ${attr}=${quote}${web}${quote}`;
        const hit = blobs.get(web);
        return hit ? ` ${attr}=${quote}${hit}${quote}` : full;
      });
      out = out.includes('<head>') ? out.replace('<head>', `<head>${hook}`) : hook + out;
      hostedHtml = html;
      hostedPage = out;
      return out;
    };

    const px = (n: number) => (n < 0 ? '' : `${n}px`);
    const applyBox = (el: HTMLElement, n: ViewNode) => {
      if (n.w === -1) el.style.width = '100%';
      else if (n.w >= 0) el.style.width = px(n.w);
      if (n.ht === -1) el.style.height = '100%';
      else if (n.ht >= 0) el.style.height = px(n.ht);
      if (n.wt) el.style.flexGrow = String(n.wt);
      const p = n.p ?? [0, 0, 0, 0];
      const m = n.m ?? [0, 0, 0, 0];
      el.style.padding = `${p[1]}px ${p[2]}px ${p[3]}px ${p[0]}px`;
      el.style.margin = `${m[1]}px ${m[2]}px ${m[3]}px ${m[0]}px`;
      if (n.bg) el.style.background = n.bg;
      if (n.bgimg) {
        const url = assetUrl(n.bgimg);
        if (url) el.style.backgroundImage = `url("${url}")`;
      }
      if (n.rad) el.style.borderRadius = `${n.rad}px`;
      if (n.stroke) el.style.border = `${n.stroke[0]}px solid ${n.stroke[1]}`;
      if (n.alpha != null && n.alpha < 1) el.style.opacity = String(n.alpha);
      if (n.el) el.style.boxShadow = `0 ${n.el}px ${n.el * 2}px rgba(0,0,0,.25)`;
      if (n.dis) el.style.opacity = '0.4';
      const g = n.g ?? 0;
      if ((g & 0x7) === 1) el.style.alignItems = 'center';
      if ((g & 0x7) === 5) el.style.alignItems = 'flex-end';
      if ((g & 0x70) === 0x10) el.style.justifyContent = 'center';
      if ((g & 0x70) === 0x50) el.style.justifyContent = 'flex-end';
      if (n.vis === 8) el.hidden = true;
      if (n.vis === 4) el.style.visibility = 'hidden';
    };

    const renderNode = (n: ViewNode): HTMLElement => {
      const box = ['linear', 'frame', 'relative', 'constraint', 'scroll', 'hscroll', 'toolbar', 'list', 'view'].includes(n.k);
      const el = document.createElement(n.k === 'button' ? 'button' : 'div');
      el.className = `av av-${n.k}`;
      el.dataset.h = String(n.h);
      if (box || n.k === 'scroll' || n.k === 'list') {
        const vertical = n.v === 1 || n.k === 'list' || n.k === 'scroll';
        el.style.display = 'flex';
        el.style.flexDirection = n.k === 'hscroll' || (!vertical && n.k === 'linear') ? 'row' : 'column';
        if (n.k === 'frame' || n.k === 'relative' || n.k === 'constraint') el.style.position = 'relative';
      }
      applyBox(el, n);
      if (n.k === 'text' || n.k === 'button' || n.k === 'toolbar') {
        el.textContent = n.text ?? '';
        if (n.tc) el.style.color = n.tc;
        if (n.ts) el.style.fontSize = `${n.ts}px`;
        if (n.st) el.style.fontWeight = '700';
        el.style.textAlign = (n.g ?? 0) & 1 ? 'center' : '';
      } else if (n.k === 'edit') {
        const input = document.createElement('input');
        input.className = 'apk-field';
        input.value = n.text ?? '';
        input.placeholder = n.hint ?? '';
        if (n.pw) input.type = 'password';
        if (n.tc) input.style.color = n.tc;
        input.addEventListener('input', () => apk_input(n.h, input.value));
        el.appendChild(input);
      } else if (n.k === 'check' || n.k === 'switch' || n.k === 'radio') {
        const input = document.createElement('input');
        input.type = n.k === 'radio' ? 'radio' : 'checkbox';
        input.checked = !!n.ck;
        input.addEventListener('change', (ev) => {
          ev.stopPropagation();
          refresh(() => apk_click(n.h));
        });
        el.appendChild(input);
        el.append(n.text ?? '');
      } else if (n.k === 'image' || n.k === 'imagebutton') {
        if (n.img) {
          const img = document.createElement('img');
          img.src = assetUrl(n.img);
          img.alt = '';
          img.style.width = n.w > 0 ? px(n.w) : '100%';
          img.style.height = n.ht > 0 ? px(n.ht) : 'auto';
          el.appendChild(img);
        }
      } else if (n.k === 'seek' || n.k === 'progress') {
        const input = document.createElement('input');
        input.type = 'range';
        input.max = String(n.max ?? 100);
        input.value = String(n.prog ?? 0);
        input.style.width = '100%';
        el.appendChild(input);
      } else if (n.k === 'web') {
        if (n.html) {
          const frame = document.createElement('iframe');
          frame.className = 'apk-web';
          // Blob asset URLs belong to this page, so the frame stays same-origin.
          frame.sandbox = 'allow-scripts allow-forms allow-same-origin allow-popups';
          frame.title = n.url || 'WebView';
          const pageHtml = hostPage(n.html);
          void webCacheReady.then(async () => {
            const cache = await caches.open("neko-apk");
            await cache.put("/__neko_frame.html", new Response(pageHtml, {
              headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" },
            }));
            frame.src = "/__neko_frame.html";
          });
          el.appendChild(frame);
        } else if (n.url && /^https?:\/\//.test(n.url) && !n.url.includes('://localhost')) {
          const frame = document.createElement('iframe');
          frame.className = 'apk-web';
          frame.sandbox = 'allow-scripts allow-forms allow-popups';
          frame.src = n.url;
          frame.title = n.url;
          el.appendChild(frame);
        } else {
          el.textContent = n.url || '';
        }
      }
      if ((n.click || n.k === 'button' || n.k === 'imagebutton') && n.k !== 'check' && n.k !== 'switch' && n.k !== 'radio' && n.k !== 'edit') {
        el.style.cursor = 'pointer';
        el.addEventListener('click', (ev) => {
          ev.stopPropagation();
          refresh(() => {
            document.querySelectorAll<HTMLInputElement>("#apk-body .apk-field").forEach((input) => {
              const host = input.parentElement;
              const handle = Number(host?.dataset.h || 0);
              if (handle) apk_input(handle, input.value);
            });
            return apk_click(n.h);
          });
        });
      }
      for (const child of n.c ?? []) {
        if (child) el.appendChild(renderNode(child));
      }
      return el;
    };

    const paint = (raw: string) => {
      let ui: ApkUi;
      try {
        ui = JSON.parse(raw) as ApkUi;
      } catch (e) {
        addLog(`UI json: ${e}`, 'system');
        return;
      }
      canvas.hidden = true;
      apkStage.hidden = false;
      apkTitle.textContent = ui.title || ui.label || ui.package || '';
      apkBody.replaceChildren();
      if (ui.error) {
        const banner = document.createElement('div');
        banner.className = 'apk-error';
        banner.textContent = ui.error;
        apkBody.appendChild(banner);
      }
      if (ui.root) apkBody.appendChild(renderNode(ui.root));
      const old = apkBody.querySelectorAll('.apk-toast, .apk-dialog-back');
      old.forEach((n) => n.remove());
      const toast = ui.toasts?.[ui.toasts.length - 1];
      if (toast) {
        const t = document.createElement('div');
        t.className = 'apk-toast';
        t.textContent = toast;
        apkBody.appendChild(t);
      }
      const dialog = ui.dialogs?.[ui.dialogs.length - 1];
      if (dialog) {
        const back = document.createElement('div');
        back.className = 'apk-dialog-back';
        const card = document.createElement('div');
        card.className = 'apk-dialog';
        if (dialog.title) {
          const h = document.createElement('h3');
          h.textContent = dialog.title;
          card.appendChild(h);
        }
        if (dialog.message) {
          const p = document.createElement('p');
          p.textContent = dialog.message;
          card.appendChild(p);
        }
        if (dialog.view) card.appendChild(renderNode(dialog.view));
        dialog.items.forEach((item, i) => {
          const b = document.createElement('button');
          b.className = 'apk-item';
          b.textContent = item;
          b.addEventListener('click', () => refresh(() => apk_dialog(dialog.obj, 0, i)));
          card.appendChild(b);
        });
        for (const b of dialog.buttons) {
          const btn = document.createElement('button');
          btn.textContent = b.label;
          btn.addEventListener('click', () => refresh(() => apk_dialog(dialog.obj, b.which, -1)));
          card.appendChild(btn);
        }
        back.appendChild(card);
        apkBody.appendChild(back);
      }
      apkLogcat.textContent = get_dalvik_logs() || '(no logcat)';
      syncBim();
    };

    const refresh = (fn: () => string) => {
      try {
        paint(fn());
      } catch (e) {
        addLog(`APK event error: ${e}`, 'system');
      }
    };

    const openApk = (bytes: Uint8Array, name: string) => {
      bim?.stop();
      bim = null;
      assetUrls.forEach((url) => URL.revokeObjectURL(url));
      assetUrls.clear();
      hostedHtml = '';
      hostedPage = '';
      if (!load_apk(bytes)) {
        addLog(`Could not read ${name}`, 'system');
        return;
      }
      addLog(`${name}: ${get_apk_info()}`, 'info');
      const launched = launch_apk();
      try {
        run_dalvik_batch(1);
      } catch (e) {
        addLog(String(e), 'system');
      }
      paint(apk_ui());
      addLog(launched ? `Running ${name}` : `Launch failed for ${name}`, launched ? 'success' : 'system');
    };

    const readApk = (file: File) => {
      if (file.size > MAX_UPLOAD_BYTES) {
        addLog(`APK too large (${file.size} bytes). Limit is ${MAX_UPLOAD_BYTES}.`, 'system');
        return;
      }
      const reader = new FileReader();
      reader.onload = () => openApk(new Uint8Array(reader.result as ArrayBuffer), file.name);
      reader.onerror = () => addLog('Failed to read APK file', 'system');
      reader.readAsArrayBuffer(file);
    };

    document.getElementById('btn-upload-apk')!.addEventListener('click', () => apkInput.click());
    apkInput.addEventListener('change', () => {
      const file = apkInput.files?.[0];
      apkInput.value = '';
      if (file) readApk(file);
    });
    document.getElementById('btn-run-apk')!.addEventListener('click', () => {
      try {
        const launched = launch_apk();
        run_dalvik_batch(1);
        paint(apk_ui());
        if (!launched) addLog('Launch failed — showing whatever opened', 'system');
      } catch (e) {
        addLog(`APK run error: ${e}`, 'system');
      }
    });
    document.getElementById('apk-back')!.addEventListener('click', () => refresh(() => apk_back()));
    apkStage.addEventListener('dragover', (ev) => ev.preventDefault());
    apkStage.addEventListener('drop', (ev) => {
      ev.preventDefault();
      const file = ev.dataTransfer?.files?.[0];
      if (file) readApk(file);
    });

  } catch (err) {
    statusText.textContent = 'Failed to load Wasm module ✗';
    statusIndicator.classList.add('error');
    addLog(`Error: ${err}`, 'system');
    console.error('Wasm init failed:', err);
  }
}

main();
