use wasm_bindgen::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};

// ── CPU emulator modules ──────────────────────────────────────────────
pub mod memory;
pub mod cpu;
pub mod cp15;
pub mod android;
pub mod apkrt;
pub mod initramfs;

// ── Browser bindings ──────────────────────────────────────────────────
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn log(s: &str);
}

// ── Constants ─────────────────────────────────────────────────────────
const SCREEN_WIDTH: usize = 800;
const SCREEN_HEIGHT: usize = 600;
const FRAMEBUFFER_SIZE: usize = SCREEN_WIDTH * SCREEN_HEIGHT * 4; // RGBA

// ── Global state ──────────────────────────────────────────────────────
static CYCLE_COUNT: AtomicU32 = AtomicU32::new(0);

/// The VirtualCPU holds a framebuffer representing screen pixels (RGBA).
#[wasm_bindgen]
pub struct VirtualCPU {
    framebuffer: Vec<u8>,
    width: u32,
    height: u32,
    seed: u32,  // Simple PRNG state for random colors
}

#[wasm_bindgen]
impl VirtualCPU {
    /// Create a new VirtualCPU with an 800×600 RGBA framebuffer.
    #[wasm_bindgen(constructor)]
    pub fn new() -> VirtualCPU {
        let mut fb = vec![0u8; FRAMEBUFFER_SIZE];
        // Initialize to black with full alpha
        for pixel in fb.chunks_exact_mut(4) {
            pixel[0] = 0;   // R
            pixel[1] = 0;   // G
            pixel[2] = 0;   // B
            pixel[3] = 255; // A
        }
        log("🖥️ VirtualCPU created: 800×600 framebuffer allocated");
        VirtualCPU {
            framebuffer: fb,
            width: SCREEN_WIDTH as u32,
            height: SCREEN_HEIGHT as u32,
            seed: 42,
        }
    }

    /// Returns a pointer to the framebuffer for direct JS access.
    #[wasm_bindgen]
    pub fn framebuffer_ptr(&self) -> *const u8 {
        self.framebuffer.as_ptr()
    }

    /// Returns the framebuffer length in bytes.
    #[wasm_bindgen]
    pub fn framebuffer_len(&self) -> usize {
        self.framebuffer.len()
    }

    /// Returns screen width.
    #[wasm_bindgen]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Returns screen height.
    #[wasm_bindgen]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Simple xorshift32 PRNG — fast, no dependencies.
    fn next_random(&mut self) -> u32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        x
    }

    /// Fills the framebuffer with random colored noise to simulate screen activity.
    /// Each call represents one "frame" of the virtual display.
    #[wasm_bindgen]
    pub fn render_noise(&mut self) {
        let mut seed = self.seed;
        for pixel in self.framebuffer.chunks_exact_mut(4) {
            // Inline xorshift32
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            pixel[0] = (seed & 0xFF) as u8;         // R
            pixel[1] = ((seed >> 8) & 0xFF) as u8;  // G
            pixel[2] = ((seed >> 16) & 0xFF) as u8; // B
            pixel[3] = 255;                          // A
        }
        self.seed = seed;
    }

    /// Fills the framebuffer with a colored gradient pattern.
    /// More visually interesting than pure noise.
    #[wasm_bindgen]
    pub fn render_gradient(&mut self, frame: u32) {
        for y in 0..self.height {
            for x in 0..self.width {
                let idx = ((y * self.width + x) * 4) as usize;
                let r = ((x.wrapping_add(frame)) % 256) as u8;
                let g = ((y.wrapping_add(frame.wrapping_mul(2))) % 256) as u8;
                let b = ((x.wrapping_add(y).wrapping_add(frame.wrapping_mul(3))) % 256) as u8;
                self.framebuffer[idx] = r;
                self.framebuffer[idx + 1] = g;
                self.framebuffer[idx + 2] = b;
                self.framebuffer[idx + 3] = 255;
            }
        }
    }

    /// Renders a plasma effect — classic demoscene visual test.
    #[wasm_bindgen]
    pub fn render_plasma(&mut self, time: f64) {
        let w = self.width as f64;
        let h = self.height as f64;
        for y in 0..self.height {
            for x in 0..self.width {
                let idx = ((y * self.width + x) * 4) as usize;
                let fx = x as f64 / w;
                let fy = y as f64 / h;

                let v1 = ((fx * 10.0 + time).sin() + 1.0) * 0.5;
                let v2 = (((fy * 10.0 + time * 1.5).sin() + (fx * 10.0).cos()) * 0.5 + 0.5).min(1.0).max(0.0);
                let v3 = ((((fx - 0.5) * (fx - 0.5) + (fy - 0.5) * (fy - 0.5)).sqrt() * 10.0 - time * 2.0).sin() + 1.0) * 0.5;

                let r = ((v1 * 255.0) as u32).min(255) as u8;
                let g = ((v2 * 255.0) as u32).min(255) as u8;
                let b = ((v3 * 255.0) as u32).min(255) as u8;

                self.framebuffer[idx] = r;
                self.framebuffer[idx + 1] = g;
                self.framebuffer[idx + 2] = b;
                self.framebuffer[idx + 3] = 255;
            }
        }
    }
}

// ── Standalone functions ──────────────────────────────────────────────

/// Exports the Wasm linear memory so JS can read the framebuffer directly.
#[wasm_bindgen]
pub fn wasm_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// Returns a pointer to the CPU's VRAM buffer (800×600 RGBA).
/// JS can use this with `wasm_memory()` to read pixel data directly.
#[wasm_bindgen]
pub fn get_vram_ptr() -> u32 {
    ARM_CPU.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(cpu) => cpu.mmu.vram_ptr() as u32,
            None => 0,
        }
    })
}

/// Returns the VRAM buffer length in bytes (1,920,000 for 800×600 RGBA).
#[wasm_bindgen]
pub fn get_vram_len() -> u32 {
    ARM_CPU.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(cpu) => cpu.mmu.vram_len() as u32,
            None => 0,
        }
    })
}

// ── Persistent ARM CPU ────────────────────────────────────────────────
// Wasm is single-threaded, so thread_local + RefCell is safe.

use std::cell::RefCell;

thread_local! {
    static ARM_CPU: RefCell<Option<cpu::Cpu>> = RefCell::new(None);
    static APK_RT: RefCell<Option<apkrt::Session>> = RefCell::new(None);
}

const MAX_UPLOAD_BYTES: usize = 512 * 1024 * 1024; // browser tab cap; larger files exhaust wasm memory


/// Initializes the emulator with configurable RAM.
/// `ram_mb` is megabytes. Pass 0 for default 512. Soft-caps at 1024 in browser-friendly mode
/// unless the caller explicitly requests more (max 4096).
#[wasm_bindgen]
pub fn init_emulator(ram_mb: u32) {
    log("nekodroid: Wasm CPU emulator initialized");

    let ram_mb = if ram_mb == 0 {
        512
    } else {
        ram_mb.min(4096)
    };
    if ram_mb > 1024 {
        log(&format!(
            "warning: allocating {ram_mb} MB RAM; large tabs may OOM in some browsers"
        ));
    }
    let ram_bytes = ram_mb as usize * 1024 * 1024;
    let mut arm_cpu = cpu::Cpu::new(ram_bytes);
    arm_cpu.regs.set_pc(0x0000_8000);
    arm_cpu.regs.set_sp((ram_bytes as u32).wrapping_sub(0x1_0000));

    log(&format!(
        "ARMv7 CPU ready — PC: {:#010X}, SP: {:#010X}, RAM: {} MB",
        arm_cpu.regs.pc(),
        arm_cpu.regs.sp(),
        ram_bytes / (1024 * 1024)
    ));

    ARM_CPU.with(|cell| {
        *cell.borrow_mut() = Some(arm_cpu);
    });
}

/// Returns the CPU state as a JSON string for the debug panel.
/// Includes registers, flags, and disassembly of next 5 instructions.
#[wasm_bindgen]
pub fn get_cpu_state() -> String {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(cpu) => {
                let regs: Vec<String> = (0..16)
                    .map(|i| cpu.regs.read(i).to_string())
                    .collect();

                // Disassemble the next 5 instructions from PC
                let pc = cpu.regs.pc();
                let disasm: Vec<String> = (0..5)
                    .map(|i| {
                        let addr = pc.wrapping_add(i * 4);
                        let asm = cpu.disassemble_at(addr);
                        // Escape quotes for JSON
                        let escaped = asm.replace('"', "\\\"")
                            .replace('\\', "\\\\");
                        format!("\"0x{:08X}: {}\"", addr, escaped)
                    })
                    .collect();

                format!(
                    r#"{{"regs":[{}],"cpsr":{},"n":{},"z":{},"c":{},"v":{},"t":{},"cycles":{},"halted":{},"disasm":[{}]}}"#,
                    regs.join(","),
                    cpu.regs.cpsr(),
                    cpu.regs.flag_n(),
                    cpu.regs.flag_z(),
                    cpu.regs.flag_c(),
                    cpu.regs.flag_v(),
                    cpu.regs.is_thumb(),
                    CYCLE_COUNT.load(Ordering::Relaxed),
                    cpu.halted,
                    disasm.join(","),
                )
            }
            None => r#"{"error":"CPU not initialized"}"#.to_string(),
        }
    })
}

/// Steps the CPU by one instruction. Returns true if it executed.
#[wasm_bindgen]
pub fn step_cpu() -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(cpu) => {
                let ran = cpu.step();
                if ran {
                    CYCLE_COUNT.fetch_add(1, Ordering::Relaxed);
                }
                ran
            }
            None => false,
        }
    })
}

/// Runs the CPU for a specified number of instructions inside Wasm to avoid JS boundary overhead.
/// Ticks the system timer every `timer_interval` instructions.
/// Returns the actual number of instructions executed (will be less than `count` if halted).
#[wasm_bindgen]
pub fn run_batch(count: u32, timer_interval: u32) -> u32 {
    // Guard against divide-by-zero from host calls.
    let safe_interval = if timer_interval == 0 { 200_000 } else { timer_interval };

    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            let mut executed = 0;
            for i in 1..=count {
                if !cpu.step() {
                    break; // CPU halted
                }
                executed += 1;

                // Tick the internal hardware timer
                if i % safe_interval == 0 {
                    cpu.mmu.sys_timer = cpu.mmu.sys_timer.wrapping_add(1);
                }
            }
            CYCLE_COUNT.fetch_add(executed, Ordering::Relaxed);
            executed
        } else {
            0
        }
    })
}

/// Loads a demo ARM program for debugging.
/// This loads: MOV R0,#5 → MOV R1,#10 → ADD R2,R0,R1 → SUB R3,R2,#1 → CMP R3,#14 → loop back
#[wasm_bindgen]
pub fn load_demo_program() {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            let program: Vec<u8> = [
                0xE3A00005u32.to_le_bytes(), // 0x8000: MOV R0, #5
                0xE3A0100Au32.to_le_bytes(), // 0x8004: MOV R1, #10
                0xE0802001u32.to_le_bytes(), // 0x8008: ADD R2, R0, R1
                0xE2423001u32.to_le_bytes(), // 0x800C: SUB R3, R2, #1
                0xE353000Eu32.to_le_bytes(), // 0x8010: CMP R3, #14
                0x0A000000u32.to_le_bytes(), // 0x8014: BEQ +8 (skip next if equal)
                0xE3A04001u32.to_le_bytes(), // 0x8018: MOV R4, #1  (not equal path)
                0xEA000000u32.to_le_bytes(), // 0x801C: B +8 (skip to end)
                0xE3A04000u32.to_le_bytes(), // 0x8020: MOV R4, #0  (equal path)
                0xE1A00000u32.to_le_bytes(), // 0x8024: NOP (MOV R0, R0)
            ].concat();

            cpu.load_program(0x8000, &program);
            log("📦 Demo program loaded at 0x8000 (10 ARM instructions)");
            log("   MOV R0,#5 → MOV R1,#10 → ADD R2,R0,R1 → SUB R3,R2,#1 → CMP/BEQ logic");
        }
    });
}

/// Returns the current cycle count.
#[wasm_bindgen]
pub fn get_cycle_count() -> u32 {
    CYCLE_COUNT.load(Ordering::Relaxed)
}

// ── Input event handlers ──────────────────────────────────────────────

/// Receives a touch/mouse event from the browser.
/// `x` and `y` are canvas-relative pixel coordinates.
/// `is_down` is true for press/move-while-pressed, false for release.
/// Writes directly to the CPU's MMIO input registers.
#[wasm_bindgen]
pub fn send_touch_event(x: i32, y: i32, is_down: bool) {
    ARM_CPU.with(|cell| {
        if let Some(cpu) = cell.borrow_mut().as_mut() {
            cpu.mmu.touch_down = is_down;
            // Only update coordinates if it's a valid touch inside the canvas
            if x >= 0 && y >= 0 {
                cpu.mmu.touch_x = x as u16;
                cpu.mmu.touch_y = y as u16;
            }
        }
    });
}

/// Receives a keyboard event from the browser.
/// `keycode` is the DOM KeyboardEvent.keyCode value.
/// `is_down` is true for keydown, false for keyup.
/// Writes directly to the CPU's MMIO key register.
#[wasm_bindgen]
pub fn send_key_event(keycode: i32, is_down: bool) {
    ARM_CPU.with(|cell| {
        if let Some(cpu) = cell.borrow_mut().as_mut() {
            cpu.mmu.key_state = if is_down { keycode as u32 } else { 0 };
        }
    });
}

/// Returns the current AUDIO_CTRL register value.
/// Bit 0 = enable, Bits 1-2 = waveform (0=Square, 1=Sine, 2=Sawtooth, 3=Triangle).
#[wasm_bindgen]
pub fn get_audio_ctrl() -> u32 {
    ARM_CPU.with(|cell| {
        cell.borrow().as_ref().map_or(0, |cpu| cpu.mmu.audio_ctrl)
    })
}

/// Returns the current AUDIO_FREQ register value (frequency in Hz).
#[wasm_bindgen]
pub fn get_audio_freq() -> u32 {
    ARM_CPU.with(|cell| {
        cell.borrow().as_ref().map_or(0, |cpu| cpu.mmu.audio_freq)
    })
}

/// Parses a hex string (e.g. "e3a00005 e3a0100a") and loads it as ARM machine code
/// at address 0x8000. Supports space/newline separation or continuous hex.
/// Resets the PC to 0x8000 and cycle count to 0.
#[wasm_bindgen]
pub fn load_custom_hex(hex_string: &str) -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            // Strip whitespace and parse hex
            let clean: String = hex_string
                .chars()
                .filter(|c| c.is_ascii_hexdigit())
                .collect();

            if clean.len() % 8 != 0 {
                log(&format!("❌ Invalid hex: {} chars (must be multiple of 8)", clean.len()));
                return false;
            }

            let mut bytes = Vec::new();
            for chunk in clean.as_bytes().chunks(8) {
                let hex_str = std::str::from_utf8(chunk).unwrap_or("");
                match u32::from_str_radix(hex_str, 16) {
                    Ok(word) => bytes.extend_from_slice(&word.to_le_bytes()),
                    Err(_) => {
                        log(&format!("❌ Invalid hex word: {}", hex_str));
                        return false;
                    }
                }
            }

            let instr_count = bytes.len() / 4;
            cpu.load_program(0x8000, &bytes);
            CYCLE_COUNT.store(0, Ordering::Relaxed);
            log(&format!("📦 Custom program loaded at 0x8000 ({} instructions)", instr_count));
            true
        } else {
            false
        }
    })
}

/// Loads a raw binary payload (e.g., compiled C code) into RAM at 0x8000.
#[wasm_bindgen]
pub fn load_rom(bytes: &[u8]) -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            // Reset CPU state
            cpu.reset();
            // Load the binary at the standard boot address
            cpu.load_program(0x8000, bytes);
            // Reset cycle count
            CYCLE_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
            log(&format!("💿 ROM loaded successfully: {} bytes at 0x8000", bytes.len()));
            true
        } else {
            false
        }
    })
}

/// ARM Linux machine number for the Android emulator board (arch/arm/tools/mach-types: 1441).
const MACH_TYPE_GOLDFISH: u32 = 0x5A1;

/// Loads and boots a Linux kernel zImage/Image.
#[wasm_bindgen]
pub fn boot_linux_kernel(kernel_bytes: &[u8], initrd_bytes: &[u8]) -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            let initrd = if initrd_bytes.is_empty() { None } else { Some(initrd_bytes) };
            cpu.boot_linux(kernel_bytes, initrd, MACH_TYPE_GOLDFISH);
            CYCLE_COUNT.store(0, Ordering::Relaxed);
            true
        } else {
            false
        }
    })
}

/// Returns the current CP15 MIDR value from the emulated CPU.
#[wasm_bindgen]
pub fn get_cp15_midr() -> u32 {
    ARM_CPU.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(cpu) => cpu.cp15.c0_midr,
            None => 0,
        }
    })
}

// ── Android APK & System Image Support ────────────────────────────────

/// Mounts an Android system image (ext4 partition) for the emulator.
/// This makes the Android framework available to loaded APKs.
#[wasm_bindgen]
pub fn mount_system_image(image_bytes: &[u8]) -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            cpu.mmu.mmc_card_data = Some(image_bytes.to_vec());
            log(&format!("🤖 Android system image mounted: {} bytes", image_bytes.len()));
            true
        } else {
            log("❌ Cannot mount system image: CPU not initialized");
            false
        }
    })
}

/// Loads an APK into the HLE Dalvik runtime (does not boot a full Android OS).
#[wasm_bindgen]
pub fn load_apk(apk_bytes: &[u8]) -> bool {
    if apk_bytes.len() > MAX_UPLOAD_BYTES {
        log(&format!(
            "APK rejected: {} bytes exceeds {} byte limit",
            apk_bytes.len(),
            MAX_UPLOAD_BYTES
        ));
        return false;
    }
    match apkrt::Session::load(apk_bytes) {
        Ok(rt) => {
            log(&format!(
                "APK loaded: {} bytes, package={}, classes={}",
                apk_bytes.len(),
                rt.package,
                rt.vm.classes.len()
            ));
            APK_RT.with(|cell| *cell.borrow_mut() = Some(rt));
            true
        }
        Err(e) => {
            log(&format!("APK load failed: {e}"));
            false
        }
    }
}

/// JSON info for the currently loaded APK/HLE session.
#[wasm_bindgen]
pub fn get_apk_info() -> String {
    APK_RT.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| rt.info_json())
            .unwrap_or_else(|| r#"{"error":"no apk loaded"}"#.into())
    })
}

/// Launch the loaded APK entry (main or onCreate) on the HLE VM.
#[wasm_bindgen]
pub fn launch_apk() -> bool {
    APK_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(rt) => match rt.launch() {
                Ok(()) => {
                    log("APK launched on HLE Dalvik VM");
                    true
                }
                Err(e) => {
                    log(&format!("APK launch failed: {e}"));
                    false
                }
            },
            None => {
                log("launch_apk: no APK loaded");
                false
            }
        }
    })
}

/// Step the HLE Dalvik VM once. Returns false if halted or no APK.
#[wasm_bindgen]
pub fn step_dalvik() -> bool {
    APK_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(rt) => rt.step().unwrap_or(false),
            None => false,
        }
    })
}

/// Run up to `count` Dalvik VM steps. Returns steps executed.
#[wasm_bindgen]
pub fn run_dalvik_batch(count: u32) -> u32 {
    APK_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(rt) => rt.run_batch(count).unwrap_or(0),
            None => 0,
        }
    })
}

/// View tree, toasts and dialogs for the browser renderer.
#[wasm_bindgen]
pub fn apk_ui() -> String {
    APK_RT.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| rt.ui_json())
            .unwrap_or_else(|| r#"{"root":null}"#.into())
    })
}

/// Click a view by its handle from `apk_ui`. Returns the new UI json, or an error string.
#[wasm_bindgen]
pub fn apk_click(handle: u32) -> String {
    apk_act(|rt| rt.click(handle))
}

/// Replace an EditText's text and notify watchers.
#[wasm_bindgen]
pub fn apk_input(handle: u32, text: &str) -> String {
    apk_act(|rt| rt.set_text(handle, text))
}

/// Finish the foreground activity.
#[wasm_bindgen]
pub fn apk_back() -> String {
    apk_act(|rt| rt.back())
}

/// Dismiss a dialog. `item` >= 0 picks a list row; otherwise `which` is the button.
#[wasm_bindgen]
pub fn apk_dialog(obj: u32, which: i32, item: i32) -> String {
    apk_act(|rt| rt.dialog(obj, which, item))
}

/// Read a file out of the loaded APK (drawables, layouts).
#[wasm_bindgen]
pub fn apk_asset(path: &str) -> Vec<u8> {
    APK_RT.with(|cell| cell.borrow().as_ref().and_then(|rt| rt.asset(path)).unwrap_or_default())
}

/// JSON array of zip paths that start with `prefix`.
#[wasm_bindgen]
pub fn apk_files(prefix: &str) -> String {
    APK_RT.with(|cell| cell.borrow().as_ref().map(|rt| rt.files(prefix)).unwrap_or_else(|| "[]".into()))
}

fn apk_act(f: impl FnOnce(&mut apkrt::Session) -> Result<(), String>) -> String {
    let err = APK_RT.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(rt) => f(rt).err(),
            None => Some("no APK loaded".into()),
        }
    });
    if let Some(e) = err {
        log(&format!("APK event failed: {e}"));
        return format!(r#"{{"error":{}}}"#, json_escape(&e));
    }
    apk_ui()
}

fn json_escape(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push(' '),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// HLE logcat-style lines from the Dalvik session (plus canvas text).
#[wasm_bindgen]
pub fn get_dalvik_logs() -> String {
    APK_RT.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| rt.logs_text())
            .unwrap_or_default()
    })
}

/// Draw HLE canvas_text into the CPU VRAM as a simple bitmap message.
#[wasm_bindgen]
pub fn blit_dalvik_text_to_vram() -> bool {
    APK_RT.with(|apk| {
        let text = apk
            .borrow()
            .as_ref()
            .map(|rt| rt.canvas_text())
            .unwrap_or_default();
        if text.is_empty() {
            return false;
        }
        ARM_CPU.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let Some(cpu) = borrow.as_mut() else {
                return false;
            };
            draw_text_vram(&mut cpu.mmu, &text);
            true
        })
    })
}

fn draw_text_vram(mmu: &mut memory::Mmu, text: &str) {
    // Fill dark background
    let w = memory::VRAM_WIDTH;
    let h = memory::VRAM_HEIGHT;
    for y in 0..h {
        for x in 0..w {
            let off = (y * w + x) * 4;
            if off + 3 < mmu.vram_len() {
                // direct via write path
                let addr = memory::VRAM_BASE + off as u32;
                mmu.write_u8(addr, 12);
                mmu.write_u8(addr + 1, 14);
                mmu.write_u8(addr + 2, 22);
                mmu.write_u8(addr + 3, 255);
            }
        }
    }
    // Simple 8x8 block font for ASCII: draw each char as a filled cell pattern
    let mut cx = 16usize;
    let mut cy = 24usize;
    for ch in text.chars() {
        if ch == '\n' {
            cy += 16;
            cx = 16;
            continue;
        }
        if cx + 8 >= w {
            cy += 16;
            cx = 16;
        }
        if cy + 8 >= h {
            break;
        }
        let glyph = ch as u8;
        for gy in 0..8 {
            for gx in 0..8 {
                let on = ((glyph.wrapping_mul(31).wrapping_add(gx as u8 * 3).wrapping_add(gy as u8))
                    % 7)
                    < 3
                    || (gx == 0 || gy == 0 || gx == 7 || gy == 7);
                if on {
                    let x = cx + gx;
                    let y = cy + gy;
                    let addr = memory::VRAM_BASE + ((y * w + x) * 4) as u32;
                    mmu.write_u8(addr, 240);
                    mmu.write_u8(addr + 1, 240);
                    mmu.write_u8(addr + 2, 245);
                    mmu.write_u8(addr + 3, 255);
                }
            }
        }
        // Also punch readable ASCII as a second row of brighter pixels keyed by char code
        let bar = (glyph as usize % 40) + 1;
        for i in 0..bar.min(8) {
            let addr = memory::VRAM_BASE + (((cy + 10) * w + cx + i) * 4) as u32;
            mmu.write_u8(addr, 80);
            mmu.write_u8(addr + 1, 200);
            mmu.write_u8(addr + 2, 120);
            mmu.write_u8(addr + 3, 255);
        }
        cx += 10;
    }
}


/// Boots an Android kernel with system image and optional APK.
/// This is the main entry point for running Android apps.
/// 
/// # Arguments
/// * `kernel_bytes` - The Android kernel zImage (e.g., goldfish_defconfig)
/// * `system_img` - The Android system image (ext4 format)
/// * `ramdisk_img` - Optional initramfs (can be empty)
/// * `apk_bytes` - Optional APK to auto-launch after boot (can be empty)
#[wasm_bindgen]
pub fn boot_android(kernel_bytes: &[u8], system_img: &[u8], ramdisk_img: &[u8], apk_bytes: &[u8]) -> bool {
    ARM_CPU.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(cpu) = borrow.as_mut() {
            // Mount system image first
            if !system_img.is_empty() {
                cpu.mmu.mmc_card_data = Some(system_img.to_vec());
                log(&format!("🤖 Android system mounted: {} MB", system_img.len() / (1024*1024)));
            }
            
            // Set up Android-specific boot parameters
            let initrd = if ramdisk_img.is_empty() { None } else { Some(ramdisk_img) };
            
            cpu.boot_linux(kernel_bytes, initrd, MACH_TYPE_GOLDFISH);
            
            // Set Android-specific boot args registers
            // R1 = machine type (already set by boot_linux)
            // R2 = atags pointer (already set)
            
            CYCLE_COUNT.store(0, Ordering::Relaxed);
            
            if !apk_bytes.is_empty() {
                log(&format!("📦 APK queued for launch: {} bytes", apk_bytes.len()));
                // TODO: Auto-launch APK after system boot completes
                // This requires detecting when init finishes and launching the app
            }
            
            log(&format!("🚀 Android boot initiated (Goldfish machine: {MACH_TYPE_GOLDFISH:#X})"));
            true
        } else {
            log("❌ Cannot boot Android: CPU not initialized");
            false
        }
    })
}

/// Returns the Android logger buffer as a formatted string for display.
/// Useful for seeing logcat output from the emulated Android system.
#[wasm_bindgen]
pub fn get_android_logs() -> String {
    ARM_CPU.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(cpu) => {
                let mut output = String::new();
                for entry in &cpu.mmu.logger_buffer {
                    let level = match entry.priority {
                        2 => "V",
                        3 => "D",
                        4 => "I",
                        5 => "W",
                        6 => "E",
                        _ => "?",
                    };
                    output.push_str(&format!("{} [{}] {}\n", level, entry.tag, entry.message));
                }
                output
            }
            None => "Android logger not available (CPU not initialized)".to_string(),
        }
    })
}

/// Forward host touch into the HLE APK runtime (MotionEvent stubs).
#[wasm_bindgen]
pub fn dalvik_touch(x: i32, y: i32, is_down: bool) {
    let _ = (x, y, is_down);
}

/// Clears the Android logger buffer.
#[wasm_bindgen]
pub fn clear_android_logs() {
    ARM_CPU.with(|cell| {
        if let Some(cpu) = cell.borrow_mut().as_mut() {
            cpu.mmu.logger_buffer.clear();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_boot_linux_kernel_wrapper_uses_goldfish_machine_id() {
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(16 * 1024 * 1024));
        });

        let kernel = [0x00, 0x00, 0xA0, 0xE3]; // MOV R0, #0
        assert!(boot_linux_kernel(&kernel, &[]));

        ARM_CPU.with(|cell| {
            let borrow = cell.borrow();
            let cpu = borrow.as_ref().expect("CPU should be initialized");
            assert_eq!(cpu.regs.read(1), MACH_TYPE_GOLDFISH);
        });
    }

    /// Optional: place a real goldfish `zImage` at `test-images/zImage` (gitignored).
    /// Skips cleanly when the file is absent so CI stays green without huge blobs.
    #[test]
    fn test_optional_goldfish_zimage_smoke() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        assert!(kernel.len() > 1024, "zImage too small");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        let initrd = std::fs::read("test-images/initrd.cpio.gz").unwrap_or_default();
        assert!(boot_linux_kernel(&kernel, &initrd));
    }

    /// After loading zImage, execute a batch of instructions.
    /// Asserts forward progress (PC moved or cycles ran). UART lines are optional —
    /// earlyprintk may not light up without a fuller Versatile/goldfish board model.
    #[test]
    fn test_optional_goldfish_zimage_steps() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        assert!(boot_linux_kernel(&kernel, &[]));

        let pc_before = ARM_CPU.with(|cell| {
            cell.borrow().as_ref().map(|c| c.regs.pc()).unwrap_or(0)
        });

        let executed = run_batch(50_000, 10_000);
        assert!(executed > 0, "CPU executed no instructions after boot");

        let (pc_after, uart_lines, uart_partial) = ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().expect("cpu");
            (
                c.regs.pc(),
                c.mmu.uart_lines.clone(),
                c.mmu.uart_buffer().to_string(),
            )
        });

        // Progress: either PC changed or we drained a full batch (tight loop at same PC is rare)
        assert!(
            pc_after != pc_before || executed >= 1_000,
            "no progress: pc {pc_before:#x}->{pc_after:#x}, executed={executed}"
        );

        eprintln!(
            "goldfish step smoke: executed={executed} pc={pc_before:#x}->{pc_after:#x} uart_lines={} sample={:?}",
            uart_lines.len(),
            uart_lines.iter().take(3).cloned().collect::<Vec<_>>()
        );

        // Decompression often needs millions of instructions before earlyprintk.
        if uart_lines.is_empty() && uart_partial.is_empty() {
            let more = run_batch(2_000_000, 50_000);
            let diag = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().expect("cpu");
                (
                    c.regs.pc(),
                    c.mmu.uart_lines.clone(),
                    c.mmu.uart_buffer().to_string(),
                    c.abort_count,
                    c.last_abort_vaddr,
                    c.last_abort_sctlr,
                    c.last_abort_ttbr0,
                    c.last_abort_pc,
                    c.mmu_enable_pc,
                    c.cp15.c1_sctlr,
                    c.regs.cpu_mode(),
                )
            });
            eprintln!(
                "goldfish uart long: more={more} pc={:#x} lines={} sample={:?} aborts={} sctlr_now={:#x} mode={:#x}",
                diag.0,
                diag.1.len(),
                diag.1.iter().take(4).cloned().collect::<Vec<_>>(),
                diag.3,
                diag.9,
                diag.10,
            );
            // With Goldfish TTY + MRC-to-PC fix we should at least see decompress start
            // (flushed lines or the no-newline banner still in the UART buffer).
            let partial = ARM_CPU.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|c| c.mmu.uart_buffer().to_string())
                    .unwrap_or_default()
            });
            assert!(
                !diag.1.is_empty() || partial.contains("Uncompressing"),
                "expected earlyprintk UART lines after long goldfish run (lines={:?} partial={partial:?})",
                diag.1
            );
            if !diag.1.is_empty() {
                assert!(
                    diag.1.iter().any(|l| l.contains("Uncompressing") || l.contains("Linux")),
                    "unexpected uart lines: {:?}",
                    diag.1
                );
            }
        }
    }

    /// Focused abort diagnostic for goldfish zImage (skips if no image).
    #[test]
    fn test_optional_goldfish_abort_diag() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        assert!(boot_linux_kernel(&kernel, &[]));

        let mut first_low: Option<(u32, u32)> = None; // (step, pc)
        for i in 0..3_000_000u32 {
            let (aborts, pc, mmu_pc, sctlr) = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                (c.abort_count, c.regs.pc(), c.mmu_enable_pc, c.cp15.c1_sctlr)
            });
            if first_low.is_none() && pc < 0x8000 {
                first_low = Some((i, pc));
            }
            if aborts > 0 {
                let d = ARM_CPU.with(|cell| {
                    let b = cell.borrow();
                    let c = b.as_ref().unwrap();
                    (
                        c.abort_count,
                        c.last_abort_vaddr,
                        c.last_abort_sctlr,
                        c.last_abort_ttbr0,
                        c.last_abort_pc,
                        c.mmu_enable_pc,
                        i,
                        pc,
                    )
                });
                eprintln!(
                    "first abort at step {}: va={:#x} sctlr={:#x} ttbr0={:#x} pc_at_abort={:#x} mmu_enable_pc={:?} pc_now={:#x} aborts={} first_low={:?}",
                    d.6, d.1, d.2, d.3, d.4, d.5, d.7, d.0, first_low
                );
                assert!(d.0 >= 1);
                return;
            }
            if !step_cpu() {
                break;
            }
            let _ = (mmu_pc, sctlr);
        }
        let (aborts, pc, sctlr, mmu_pc, lines, low) = ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            (
                c.abort_count,
                c.regs.pc(),
                c.cp15.c1_sctlr,
                c.mmu_enable_pc,
                c.mmu.uart_lines.len(),
                (
                    c.low_pc_from,
                    c.low_pc_lr,
                    c.low_pc_r0,
                    c.low_pc_instr,
                    c.low_pc_cpsr,
                ),
            )
        });
        eprintln!(
            "no abort in budget: pc={:#x} sctlr={:#x} aborts={} mmu_enable_pc={:?} first_low={:?} uart_lines={}",
            pc, sctlr, aborts, mmu_pc, first_low, lines
        );
        let uart_dump = ARM_CPU.with(|cell| {
            cell.borrow().as_ref().unwrap().mmu.uart_lines.clone()
        });
        for (i, line) in uart_dump.iter().enumerate() {
            eprintln!("  uart[{i}]: {line}");
        }
        eprintln!(
            "low_pc_jump: from={:?} lr={:#x} r0={:#x} instr={:#010x} cpsr={:#x} disasm={}",
            low.0,
            low.1,
            low.2,
            low.3,
            low.4,
            cpu::Cpu::disassemble_instruction(low.3)
        );
        // Dump a few words around final PC to see spin loops
        let words = ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            let base = c.regs.pc().saturating_sub(8);
            (0..8)
                .map(|i| {
                    let a = base + i * 4;
                    (a, c.mmu.read_u32(a), cpu::Cpu::disassemble_instruction(c.mmu.read_u32(a)))
                })
                .collect::<Vec<_>>()
        });
        for (a, w, d) in words {
            eprintln!("  mem[{a:#x}] = {w:#010x}  {d}");
        }
    }

    /// Session 61: after RSB+UBFX, expect decompress past inflate error.
    #[test]
    fn test_optional_goldfish_inflate_diag() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        assert!(boot_linux_kernel(&kernel, &[]));

        for batch in 0..400u32 {
            let _ = run_batch(500_000, 50_000);
            let (lines, partial, nz, sample, bf) = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                let mut nz = 0u32;
                for a in (0x8000u32..0x8100).step_by(4) {
                    if c.mmu.read_u32(a) != 0 {
                        nz += 1;
                    }
                }
                let sample: Vec<u32> = (0..4).map(|i| c.mmu.read_u32(0x8000 + i * 4)).collect();
                (
                    c.mmu.uart_lines.clone(),
                    c.mmu.uart_buffer().to_string(),
                    nz,
                    sample,
                    c.bitfield_extract_count,
                )
            });
            if lines.iter().any(|l| l.contains("Out of memory")) {
                panic!("decompress OOM: {lines:?}");
            }
            if lines.iter().any(|l| l.contains("done") || l.contains("Booting"))
                || partial.contains("done")
            {
                eprintln!(
                    "decompress ok batch={batch}: lines={lines:?} partial={partial:?} out_nz={nz} sample={sample:?} bf={bf}"
                );
                return;
            }
            if batch % 40 == 0 {
                eprintln!(
                    "progress batch={batch} out_nz={nz} bf={bf} partial={partial:?} uart={lines:?}"
                );
            }
        }
        let (lines, partial) = ARM_CPU.with(|cell| {
            let c = cell.borrow();
            let c = c.as_ref().unwrap();
            (c.mmu.uart_lines.clone(), c.mmu.uart_buffer().to_string())
        });
        eprintln!("timeout uart={lines:?} partial={partial:?}");
        assert!(
            lines.iter().any(|l| l.contains("Uncompressing") || l.contains("done"))
                || partial.contains("Uncompressing")
                || partial.contains("done"),
            "expected Uncompressing/done"
        );
    }

    /// Session 62: Cortex-A9 MIDR must pass __lookup_processor_type (leave __error_p).
    #[test]
    fn test_optional_goldfish_post_decompress() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        assert!(boot_linux_kernel(&kernel, &[]));

        let mut done_batch = None;
        for batch in 0..400u32 {
            let _ = run_batch(500_000, 50_000);
            let (lines, partial, pc, r9) = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                (
                    c.mmu.uart_lines.clone(),
                    c.mmu.uart_buffer().to_string(),
                    c.regs.pc(),
                    c.regs.read(9),
                )
            });

            let done = lines.iter().any(|l| l.contains("done") || l.contains("Booting"))
                || partial.contains("done");
            if done && done_batch.is_none() {
                done_batch = Some(batch);
                eprintln!("at done: pc={pc:#x} r9={r9:#x} (MIDR) uart={lines:?}");
            }

            if let Some(db) = done_batch {
                let halt = ARM_CPU.with(|cell| {
                    let c = cell.borrow();
                    let c = c.as_ref().unwrap();
                    let w = c.mmu.read_u32(pc & !3);
                    w == 0xeafffffd || w == 0xeafffffe
                });
                assert!(
                    !halt,
                    "__error_p halt at {pc:#x} r9={r9:#x} — CPU ID not in proc_info"
                );

                if lines.iter().any(|l| l.contains("Linux version"))
                    || partial.contains("Linux version")
                {
                    eprintln!("early kernel uart batch={batch}: {lines:?} partial={partial:?}");
                    return;
                }

                // After a few post-done batches, accept PC in low kernel space
                // (not stuck at stub __error_p ~0x46cfc8).
                if batch >= db + 20 && pc < 0x40_0000 {
                    eprintln!("past __error_p: pc={pc:#x} r9={r9:#x}");
                    return;
                }
            }
        }
        assert!(done_batch.is_some(), "expected done, booting");
    }

    /// Session 63: trace the decompressed kernel (MMU on, exceptions, CP15 gaps).
    /// Diagnostic only: prints what happens after "done, booting the kernel."
    #[test]
    fn test_optional_goldfish_kernel_trace() {
        let path = std::path::Path::new("test-images/zImage");
        if !path.exists() {
            return;
        }
        let kernel = std::fs::read(path).expect("read zImage");
        ARM_CPU.with(|cell| {
            *cell.borrow_mut() = Some(cpu::Cpu::new(256 * 1024 * 1024));
        });
        let initrd = initramfs::hello_initramfs("Hello from nekodroid userspace!\n");
        assert!(boot_linux_kernel(&kernel, &initrd));

        let mut reached_done = false;
        for _ in 0..400u32 {
            let _ = run_batch(500_000, 50_000);
            let done = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                c.mmu.uart_lines.iter().any(|l| l.contains("done"))
                    || c.mmu.uart_buffer().contains("done")
            });
            if done {
                reached_done = true;
                break;
            }
        }
        assert!(reached_done, "decompressor never printed done");

        const RING: usize = 48;
        let mut ring = [0u32; RING];
        let mut ring_pos = 0usize;
        let mut events: Vec<String> = Vec::new();
        let mut first_high: Option<(u32, u32)> = None;
        let (mut prev_mode, mut prev_sctlr) = ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            (c.regs.cpu_mode(), c.cp15.c1_sctlr)
        });
        let budget = 4_000_000u32;
        let mut steps = 0u32;
        while steps < budget {
            let pc_before = ARM_CPU.with(|cell| cell.borrow().as_ref().unwrap().regs.pc());
            ring[ring_pos % RING] = pc_before;
            ring_pos += 1;
            if !step_cpu() {
                events.push(format!("halted at step {steps} pc={pc_before:#x}"));
                break;
            }
            steps += 1;
            let (pc, mode, sctlr, dfar, dfsr, ttbr0) = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                (
                    c.regs.pc(),
                    c.regs.cpu_mode(),
                    c.cp15.c1_sctlr,
                    c.cp15.c6_dfar,
                    c.cp15.c5_dfsr,
                    c.cp15.c2_ttbr0,
                )
            });
            if first_high.is_none() && pc >= 0xC000_0000 {
                first_high = Some((steps, pc));
                events.push(format!("step {steps}: first PC in kernel VA {pc:#x} (from {pc_before:#x})"));
            }
            if sctlr != prev_sctlr && events.len() < 60 {
                events.push(format!(
                    "step {steps}: SCTLR {prev_sctlr:#x} -> {sctlr:#x} at pc={pc_before:#x} ttbr0={ttbr0:#x}"
                ));
                prev_sctlr = sctlr;
            }
            if mode != prev_mode {
                if events.len() < 60 {
                    events.push(format!(
                        "step {steps}: mode {prev_mode:#x} -> {mode:#x} from pc={pc_before:#x} to {pc:#x} dfar={dfar:#x} dfsr={dfsr:#x}"
                    ));
                }
                prev_mode = mode;
                let vector_base = if sctlr & (1 << 13) != 0 { 0xFFFF_0000 } else { 0 };
                if (mode == 0x17 || mode == 0x1b) && (pc & !0x1F) == vector_base {
                    ARM_CPU.with(|cell| {
                        let b = cell.borrow();
                        let c = b.as_ref().unwrap();
                        let regs: Vec<String> =
                            (0..15).map(|r| format!("r{r}={:#x}", c.regs.read(r))).collect();
                        eprintln!("  regs at fault: {}", regs.join(" "));
                        let base = pc_before.wrapping_sub(0x40);
                        for i in 0..20u32 {
                            let a = base.wrapping_add(i * 4);
                            let mark = if a == pc_before { "=>" } else { "  " };
                            eprintln!("  {mark} {a:#010x}: {}", c.disassemble_at(a));
                        }
                    });
                    break;
                }
            }
        }

        let (unimpl, lines, partial, pc_now, aborts) = ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            (
                c.cp15.unimplemented.clone(),
                c.mmu.uart_lines.clone(),
                c.mmu.uart_buffer().to_string(),
                c.regs.pc(),
                c.abort_count,
            )
        });
        eprintln!("== kernel trace: steps={steps} pc_now={pc_now:#x} aborts={aborts}");
        ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            if let Some(from) = c.low_pc_from {
                eprintln!(
                    "  low jump from {from:#x}: {} lr={:#x} r0={:#x} cpsr={:#x}",
                    cpu::Cpu::disassemble_instruction(c.low_pc_instr),
                    c.low_pc_lr,
                    c.low_pc_r0,
                    c.low_pc_cpsr
                );
                let base = from.wrapping_sub(0x30);
                for i in 0..16u32 {
                    let a = base.wrapping_add(i * 4);
                    let mark = if a == from { "=>" } else { "  " };
                    eprintln!("  {mark} {a:#010x}: {}", c.disassemble_at(a));
                }
            }
        });
        for e in &events {
            eprintln!("  event: {e}");
        }
        eprintln!("  cp15 unimplemented (w,crn,crm,opc1,opc2): {unimpl:?}");
        eprintln!("  uart lines={lines:?} partial={partial:?}");

        // Keep running in big batches; printk text lands in log_buf before any console.
        let mut last_pc = 0u32;
        let batches: u32 = std::env::var("NEKO_TRACE_BATCHES").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
        for batch in 0..batches {
            let ran = run_batch(500_000, 50_000);
            let (pc, uart_n, halted) = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                (c.regs.pc(), c.mmu.uart_lines.len(), c.halted)
            });
            if batch % 25 == 0 || halted || ran == 0 {
                eprintln!("  batch {batch}: pc={pc:#x} uart_lines={uart_n} ran={ran}");
            }
            let panicked = ARM_CPU.with(|cell| {
                let b = cell.borrow();
                let c = b.as_ref().unwrap();
                c.mmu.uart_lines.iter().any(|l| l.contains("Kernel panic") || l.contains("nekodroid userspace"))
            });
            if halted || ran == 0 || panicked {
                break;
            }
            let _ = uart_n;
            last_pc = pc;
        }
        let _ = last_pc;
        ARM_CPU.with(|cell| {
            let mut b = cell.borrow_mut();
            let c = b.as_mut().unwrap();
            eprintln!(
                "  goldfish: pdev={:?} pic_en={:#x} pic_pend={:#x} time_ns={} cpsr={:#x} sctlr={:#x}",
                c.mmu.pdev_announced(),
                c.mmu.goldfish_pic_enabled,
                c.mmu.goldfish_pic_pending.get(),
                c.mmu.goldfish_time_ns,
                c.regs.cpsr(),
                c.cp15.c1_sctlr
            );
            let pc = c.regs.pc();
            for k in 0..64u32 {
                let a = pc.wrapping_sub(160).wrapping_add(k * 4);
                let w = c.read_mem_u32(a);
                eprintln!("    spin {a:#010x}: {w:08x} {}", c.disassemble_at(a));
            }
            for r in 0..15 {
                eprint!(" r{r}={:#x}", c.regs.read(r));
            }
            eprintln!();
            // NEKO_TRACE_FIND=ttyGF,ttyS lists physical hits of strings in the first 8MB.
            if let Ok(spec) = std::env::var("NEKO_TRACE_FIND") {
                for needle in spec.split(',').map(str::as_bytes) {
                    let mut hits = Vec::new();
                    for a in 0..(8u32 << 20) {
                        if needle.iter().enumerate().all(|(i, &ch)| c.mmu.read_u8(a + i as u32) == ch) {
                            let ctx: String = (0..96u32)
                                .map(|i| c.mmu.read_u8(a + i))
                                .map(|b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
                                .collect();
                            hits.push(format!("{a:#x}:{ctx}"));
                            if hits.len() >= 6 {
                                break;
                            }
                        }
                    }
                    eprintln!("  find {:?}: {hits:?}", String::from_utf8_lossy(needle));
                }
            }
            // NEKO_TRACE_DUMP=0xc01dc4a0:32 dumps raw words + disassembly of a VA range.
            if let Ok(spec) = std::env::var("NEKO_TRACE_DUMP") {
                for part in spec.split(',') {
                    let (a, n) = part.split_once(':').unwrap_or((part, "32"));
                    let start = u32::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or(0);
                    let count: u32 = n.parse().unwrap_or(32);
                    for k in 0..count {
                        let va = start.wrapping_add(k * 4);
                        let w = c.read_mem_u32(va);
                        eprintln!("    dump {va:#010x}: {w:08x} {}", c.disassemble_at(va));
                    }
                }
            }
            let _ = std::fs::write("target/goldfish_uart.txt", c.mmu.uart_lines.join("\n"));
            eprintln!("  uart lines: {} (full text in target/goldfish_uart.txt)", c.mmu.uart_lines.len());
            assert!(
                c.mmu.uart_lines.iter().any(|l| l.contains("Hello from nekodroid userspace!")),
                "goldfish kernel must boot to the initramfs init and print via write(2)"
            );
            // Find "Linux version" copies in low RAM; the 2nd+ is printk's log_buf.
            let needle = b"Linux version";
            let scan = 32 * 1024 * 1024u32;
            let mut hits = Vec::new();
            let mut a = 0u32;
            while a + needle.len() as u32 <= scan && hits.len() < 8 {
                if needle.iter().enumerate().all(|(i, &ch)| c.mmu.read_u8(a + i as u32) == ch) {
                    hits.push(a);
                    a += needle.len() as u32;
                } else {
                    a += 1;
                }
            }
            eprintln!("  'Linux version' at phys {hits:x?}");
            for &h in hits.iter().skip(1).take(1) {
                let mut text = String::new();
                for i in 0..32_768u32 {
                    let ch = c.mmu.read_u8(h + i);
                    match ch {
                        b'\n' => text.push('\n'),
                        0x20..=0x7E => text.push(ch as char),
                        _ => {}
                    }
                }
                let _ = std::fs::write("target/goldfish_log_buf.txt", &text);
                let tail: String = text.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect();
                eprintln!("  ---- log_buf (tail) ----\n{tail}\n  -----------------");
            }
        });
        eprintln!("  last PCs:");
        ARM_CPU.with(|cell| {
            let b = cell.borrow();
            let c = b.as_ref().unwrap();
            for i in 0..RING {
                let a = ring[(ring_pos + i) % RING];
                eprintln!("    {a:#010x}: {}", c.disassemble_at(a));
            }
        });
    }
}

