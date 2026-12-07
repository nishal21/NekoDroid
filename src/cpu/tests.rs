    use super::*;

    /// Helper: creates a CPU and loads a program at address 0.
    fn cpu_with_program(program: &[u8]) -> Cpu {
        let mut cpu = Cpu::new(4096);
        cpu.load_program(0, program);
        cpu
    }

    // ── RegisterFile tests ────────────────────────────────────────────

    #[test]
    fn test_register_read_write() {
        let mut rf = RegisterFile::new();
        rf.write(0, 0xDEADBEEF);
        assert_eq!(rf.read(0), 0xDEADBEEF);
        rf.write(REG_PC, 0x8000);
        assert_eq!(rf.pc(), 0x8000);
    }

    #[test]
    fn test_sp_lr_pc() {
        let mut rf = RegisterFile::new();
        rf.set_sp(0x7FFF_0000);
        rf.set_lr(0x0000_1234);
        rf.set_pc(0x0000_8000);
        assert_eq!(rf.sp(), 0x7FFF_0000);
        assert_eq!(rf.lr(), 0x0000_1234);
        assert_eq!(rf.pc(), 0x0000_8000);
    }

    #[test]
    fn test_cpsr_flags() {
        let mut rf = RegisterFile::new();
        assert!(!rf.flag_n());
        assert!(!rf.flag_z());

        rf.set_flag_n(true);
        rf.set_flag_z(true);
        rf.set_flag_c(true);
        rf.set_flag_v(true);
        assert!(rf.flag_n());
        assert!(rf.flag_z());
        assert!(rf.flag_c());
        assert!(rf.flag_v());

        rf.set_flag_n(false);
        assert!(!rf.flag_n());
        assert!(rf.flag_z());
    }

    #[test]
    fn test_thumb_mode() {
        let mut rf = RegisterFile::new();
        assert!(!rf.is_thumb());
        rf.set_thumb(true);
        assert!(rf.is_thumb());
        rf.set_thumb(false);
        assert!(!rf.is_thumb());
    }

    #[test]
    fn test_pc_write_alignment_by_state() {
        let mut rf = RegisterFile::new();

        // ARM state PC writes are word-aligned.
        rf.set_thumb(false);
        rf.write(REG_PC, 0x10049);
        assert_eq!(rf.pc(), 0x10048);

        // Thumb state PC writes are halfword-aligned.
        rf.set_thumb(true);
        rf.write(REG_PC, 0x20003);
        assert_eq!(rf.pc(), 0x20002);
    }

    #[test]
    fn test_update_nz() {
        let mut rf = RegisterFile::new();
        rf.update_nz(0);
        assert!(rf.flag_z());
        assert!(!rf.flag_n());
        rf.update_nz(0x8000_0000);
        assert!(!rf.flag_z());
        assert!(rf.flag_n());
    }

    // ── CPU fetch/advance tests ───────────────────────────────────────

    #[test]
    fn test_cpu_fetch_arm() {
        let mut cpu = Cpu::new(1024);
        cpu.mmu.write_u32(0, 0xE3A01001); // MOV R1, #1
        cpu.regs.set_pc(0);
        assert_eq!(cpu.fetch(), 0xE3A01001);
    }

    #[test]
    fn test_cpu_fetch_thumb() {
        let mut cpu = Cpu::new(1024);
        cpu.mmu.write_u16(0, 0x2001);
        cpu.regs.set_pc(0);
        cpu.regs.set_thumb(true);
        assert_eq!(cpu.fetch(), 0x2001);
    }

    #[test]
    fn test_cpu_advance_pc() {
        let mut cpu = Cpu::new(1024);
        cpu.regs.set_pc(0x100);
        cpu.advance_pc();
        assert_eq!(cpu.regs.pc(), 0x104);
        cpu.regs.set_thumb(true);
        cpu.advance_pc();
        assert_eq!(cpu.regs.pc(), 0x106);
    }

    #[test]
    fn test_cpu_load_program() {
        let mut cpu = Cpu::new(1024);
        let prog = [0x01, 0x10, 0xA0, 0xE3]; // MOV R1, #1 (LE)
        cpu.load_program(0x200, &prog);
        assert_eq!(cpu.regs.pc(), 0x200);
        assert_eq!(cpu.mmu.read_u32(0x200), 0xE3A01001);
    }

    // ── ALU execution tests ───────────────────────────────────────────

    #[test]
    fn test_basic_alu() {
        // MOV R0, #5   →  E3A00005
        // ADD R1, R0, #10 → E280100A
        //
        // ARM encoding for MOV R0, #5:
        //   cond=1110(AL) 001 opcode=1101 S=0 Rn=0000 Rd=0000 rotate=0000 imm8=00000101
        //   = 0xE3A00005
        //
        // ARM encoding for ADD R1, R0, #10:
        //   cond=1110(AL) 001 opcode=0100 S=0 Rn=0000 Rd=0001 rotate=0000 imm8=00001010
        //   = 0xE280100A
        let program: Vec<u8> = [
            0xE3A00005u32.to_le_bytes(), // MOV R0, #5
            0xE280100Au32.to_le_bytes(), // ADD R1, R0, #10
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #5
        assert_eq!(cpu.regs.read(0), 5, "R0 should be 5 after MOV R0, #5");

        cpu.step(); // ADD R1, R0, #10
        assert_eq!(cpu.regs.read(1), 15, "R1 should be 15 after ADD R1, R0, #10");
    }

    #[test]
    fn test_mov_register() {
        // MOV R0, #42  → E3A0002A
        // MOV R1, R0   → E1A01000 (register form: I=0, opcode=MOV, Rm=R0)
        let program: Vec<u8> = [
            0xE3A0002Au32.to_le_bytes(), // MOV R0, #42
            0xE1A01000u32.to_le_bytes(), // MOV R1, R0
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        assert_eq!(cpu.regs.read(1), 42);
    }

    #[test]
    fn test_movw_movt() {
        // MOVW R0, #0x252C → E302052C (goldfish inflate_state size pattern)
        // MOVT R0, #0x1234 → E3410234 → R0 becomes 0x1234252C
        let program: Vec<u8> = [
            0xE302052Cu32.to_le_bytes(),
            0xE3410234u32.to_le_bytes(),
        ]
        .concat();

        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(0, 0xDEAD_BEEF);
        cpu.step();
        assert_eq!(cpu.regs.read(0), 0x252C, "MOVW zero-extends imm16");
        cpu.step();
        assert_eq!(cpu.regs.read(0), 0x1234_252C, "MOVT writes top half");
        assert_eq!(
            crate::cpu::Cpu::disassemble_instruction(0xE302_052C),
            "MOVW R0, #0x252C"
        );
    }

    #[test]
    fn test_rsb_negates() {
        // MOV R0, #-15 via MVN R0, #14 → E3E0000E
        // RSBS R1, R0, #0 → E2701000  (R1 = 0 - R0 = 15, sets flags)
        let program: Vec<u8> = [
            0xE3E0000Eu32.to_le_bytes(),
            0xE2701000u32.to_le_bytes(),
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.step();
        assert_eq!(cpu.regs.read(0) as i32, -15);
        cpu.step();
        assert_eq!(cpu.regs.read(1), 15, "RSB #0 should negate");
    }

    #[test]
    fn test_ubfx_extracts_field() {
        // UBFX R1, R6, #10, #4 → E7E31556 (from goldfish zlib_inflate)
        let program: Vec<u8> = [0xE7E31556u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        // hold-like value with HCLEN=13 at bits[13:10]
        cpu.regs.write(6, (13u32 << 10) | (29 << 5) | 26);
        cpu.step();
        assert_eq!(cpu.regs.read(1), 13, "UBFX should extract HCLEN field");
    }

    #[test]
    fn test_uxth_extracts_halfword() {
        // UXTH R4, R4 → E6FF4074 (from goldfish inflate table build)
        let program: Vec<u8> = [0xE6FF4074u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(4, 0xABCD_1234);
        cpu.step();
        assert_eq!(cpu.regs.read(4), 0x1234, "UXTH should keep low halfword");
    }

    fn run_one(instr: u32, setup: &[(usize, u32)]) -> Cpu {
        let mut cpu = cpu_with_program(&instr.to_le_bytes());
        for &(r, v) in setup {
            cpu.regs.write(r, v);
        }
        cpu.step();
        cpu
    }

    #[test]
    fn test_uxtah_accumulates() {
        // UXTAH R0, R6, R0 (linux __nla_reserve: nla + nla_len)
        let cpu = run_one(0xE6F60070, &[(0, 0xFFFF_0007), (6, 0xCE87_1C20)]);
        assert_eq!(cpu.regs.read(0), 0xCE87_1C27);
    }

    #[test]
    fn test_media_reverse_and_sign_extend() {
        assert_eq!(run_one(0xE6BF0F31, &[(1, 0x1122_3344)]).regs.read(0), 0x4433_2211); // REV
        assert_eq!(run_one(0xE6BF0FB1, &[(1, 0x1122_3344)]).regs.read(0), 0x2211_4433); // REV16
        assert_eq!(run_one(0xE6FF0FB1, &[(1, 0x0000_0080)]).regs.read(0), 0xFFFF_8000); // REVSH
        assert_eq!(run_one(0xE6AF0071, &[(1, 0x0000_0080)]).regs.read(0), 0xFFFF_FF80); // SXTB
    }

    #[test]
    fn test_ssat_usat_clamp_and_set_q() {
        let cpu = run_one(0xE6A70011, &[(1, 300)]); // SSAT R0, #8, R1
        assert_eq!(cpu.regs.read(0), 127);
        assert_ne!(cpu.regs.cpsr() & (1 << 27), 0, "Q flag set on saturation");
        let cpu = run_one(0xE6E80011, &[(1, (-5i32) as u32)]); // USAT R0, #8, R1
        assert_eq!(cpu.regs.read(0), 0);
    }

    #[test]
    fn test_smmul_and_pkhbt() {
        // SMMUL R0, R1, R2: high word of signed 64-bit product
        let cpu = run_one(0xE750F211, &[(1, 0x4000_0000), (2, (-8i32) as u32)]);
        assert_eq!(cpu.regs.read(0), 0xFFFF_FFFE);
        // PKHBT R0, R1, R2, LSL #16
        let cpu = run_one(0xE6810812, &[(1, 0xAAAA_1111), (2, 0x0000_2222)]);
        assert_eq!(cpu.regs.read(0), 0x2222_1111);
    }

    #[test]
    fn test_uxtb_extracts_byte() {
        // UXTB R0, R1 → E6EF0071
        let program: Vec<u8> = [0xE6EF0071u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(1, 0xFFFFFF80);
        cpu.step();
        assert_eq!(cpu.regs.read(0), 0x80, "UXTB should zero-extend low byte");
    }

    #[test]
    fn test_bfi_inserts_field() {
        // BFI R7, R10, #0, #8 → E7C7701A (msb=7, lsb=0) from goldfish inflate
        let program: Vec<u8> = [0xE7C7701Au32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.mmu.uart_lines.push("Uncompressing Linux...".into());
        cpu.regs.write(7, 0xFFFF_FF00);
        cpu.regs.write(10, 0x5A);
        cpu.step();
        assert_eq!(cpu.regs.read(7), 0xFFFF_FF5A, "BFI should insert low byte");
    }

    #[test]
    fn test_sub_instruction() {
        // MOV R0, #20  → E3A00014
        // SUB R1, R0, #5 → E2401005
        //   cond=AL 001 opcode=0010(SUB) S=0 Rn=R0 Rd=R1 imm=5
        let program: Vec<u8> = [
            0xE3A00014u32.to_le_bytes(), // MOV R0, #20
            0xE2401005u32.to_le_bytes(), // SUB R1, R0, #5
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        assert_eq!(cpu.regs.read(1), 15);
    }

    #[test]
    fn test_cmp_sets_flags() {
        // MOV R0, #5   → E3A00005
        // CMP R0, #5   → E3500005
        //   cond=AL 001 opcode=1010(CMP) S=1 Rn=R0 Rd=0 imm=5
        let program: Vec<u8> = [
            0xE3A00005u32.to_le_bytes(), // MOV R0, #5
            0xE3500005u32.to_le_bytes(), // CMP R0, #5
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV
        cpu.step(); // CMP
        assert!(cpu.regs.flag_z(), "Z flag should be set (5 - 5 = 0)");
        assert!(!cpu.regs.flag_n(), "N flag should be clear");
    }

    #[test]
    fn test_arm_tst_sets_flags() {
        // MOV R0, #0xF0  → E3A000F0
        // MOV R1, #0x0F  → E3A0100F
        // TST R0, R1     → E1100001
        let program: Vec<u8> = [
            0xE3A000F0u32.to_le_bytes(),
            0xE3A0100Fu32.to_le_bytes(),
            0xE1100001u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();

        assert!(cpu.regs.flag_z(), "TST 0xF0 & 0x0F should set Z");
        assert_eq!(cpu.regs.read(0), 0xF0, "TST must not modify R0");
        assert_eq!(cpu.regs.read(1), 0x0F, "TST must not modify R1");
    }

    #[test]
    fn test_arm_teq_sets_flags() {
        // MOV R0, #0xAA  → E3A000AA
        // MOV R1, #0xAA  → E3A010AA
        // TEQ R0, R1     → E1300001
        let program: Vec<u8> = [
            0xE3A000AAu32.to_le_bytes(),
            0xE3A010AAu32.to_le_bytes(),
            0xE1300001u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();

        assert!(cpu.regs.flag_z(), "TEQ equal operands should set Z");
        assert!(!cpu.regs.flag_n(), "TEQ equal operands should clear N");
        assert_eq!(cpu.regs.read(0), 0xAA, "TEQ must not modify R0");
        assert_eq!(cpu.regs.read(1), 0xAA, "TEQ must not modify R1");
    }

    #[test]
    fn test_arm_cmn_sets_flags() {
        // MOV R0, #1     → E3A00001
        // CMN R0, #0xFF  → E37000FF  (1 + 255 = 256)
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(),
            0xE37000FFu32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();

        assert!(!cpu.regs.flag_z(), "CMN 1 + 255 should not set Z");
        assert!(!cpu.regs.flag_n(), "CMN 1 + 255 should keep N clear");
        assert_eq!(cpu.regs.read(0), 1, "CMN must not modify R0");
    }

    #[test]
    fn test_arm_register_shift_operand2_lsl_by_register() {
        // MOV R0, #1        -> E3A00001
        // MOV R1, #3        -> E3A01003
        // MOV R2, R0, LSL R1 -> E1A02110
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(),
            0xE3A01003u32.to_le_bytes(),
            0xE1A02110u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();

        assert_eq!(cpu.regs.read(2), 8);
    }

    #[test]
    fn test_arm_immediate_shift_special_cases() {
        // MOV R0, #0x80         -> E3A00080
        // MOV R1, R0, LSR #0    -> E1A01020  (means LSR #32 => 0)
        // MOV R2, R0, ASR #0    -> E1A02040  (means ASR #32 => 0)
        let program: Vec<u8> = [
            0xE3A00080u32.to_le_bytes(),
            0xE1A01020u32.to_le_bytes(),
            0xE1A02040u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();

        assert_eq!(cpu.regs.read(1), 0, "LSR #0 should behave as LSR #32");
        assert_eq!(cpu.regs.read(2), 0, "ASR #0 on positive value should clear to 0");
    }

    #[test]
    fn test_arm_movs_lsr_32_sets_carry_from_bit31() {
        // MOV R0, #1           -> E3A00001
        // MOV R0, R0, LSL #31  -> E1A00F80  (R0 = 0x80000000)
        // MOVS R1, R0, LSR #0  -> E1B01020  (LSR #32 => result 0, C=old bit31)
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(),
            0xE1A00F80u32.to_le_bytes(),
            0xE1B01020u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();

        assert_eq!(cpu.regs.read(1), 0);
        assert!(cpu.regs.flag_c(), "C should come from bit31 on LSR #32 form");
        assert!(cpu.regs.flag_z(), "Result zero should set Z");
    }

    #[test]
    fn test_arm_tst_updates_carry_from_shifter() {
        // MOV R0, #1           -> E3A00001
        // MVN R1, #0           -> E3E01000 (R1 = 0xFFFFFFFF)
        // TST R1, R0, LSL #31  -> E1110F80  (operand2 bit31=1, carry_out from shift=0)
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(),
            0xE3E01000u32.to_le_bytes(),
            0xE1110F80u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.regs.set_flag_c(true);
        cpu.step();
        cpu.step();
        cpu.step();

        assert!(cpu.regs.flag_n(), "Bit31 of AND result should set N");
        assert!(!cpu.regs.flag_c(), "C should be updated from shifter carry-out");
    }

    #[test]
    fn test_arm_clz() {
        // MOV R0, #1            -> E3A00001
        // CLZ R1, R0            -> E16F1F10 (31 leading zeros)
        // MVN R2, #0            -> E3E02000 (0xFFFFFFFF)
        // CLZ R3, R2            -> E16F3F12 (0 leading zeros)
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(),
            0xE16F1F10u32.to_le_bytes(),
            0xE3E02000u32.to_le_bytes(),
            0xE16F3F12u32.to_le_bytes(),
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        cpu.step();
        cpu.step();

        assert_eq!(cpu.regs.read(1), 31);
        assert_eq!(cpu.regs.read(3), 0);
    }

    // ── Branch tests ──────────────────────────────────────────────────

    #[test]
    fn test_branch_forward() {
        // B +8   → EA000000
        //   cond=AL 101 L=0 offset=0x000000
        //   target = PC_fetch + 8 + (0 << 2) = 0 + 8 = 8
        //   (skip 1 instruction)
        let program: Vec<u8> = [
            0xEA000000u32.to_le_bytes(), // B +8 (branch to addr 8)
            0xE3A00001u32.to_le_bytes(), // MOV R0, #1 (should be skipped)
            0xE3A01002u32.to_le_bytes(), // MOV R1, #2 (branch target)
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // B +8
        assert_eq!(cpu.regs.pc(), 8, "PC should jump to 8");

        cpu.step(); // MOV R1, #2
        assert_eq!(cpu.regs.read(1), 2);
        assert_eq!(cpu.regs.read(0), 0, "R0 should still be 0 (MOV R0,#1 was skipped)");
    }

    #[test]
    fn test_branch_backward() {
        // Set up a tiny loop:
        // 0x00: MOV R0, #0       → E3A00000
        // 0x04: ADD R0, R0, #1   → E2800001
        // 0x08: B -8 (back to 0x04) → EAFFFFFD
        //   offset = -2 in instruction words → 0xFFFFFD sign-extended
        //   target = 0x08 + 8 + (0x3FFFFFD << 2)... let me compute:
        //   24-bit: 0xFFFFFD, sign-extend → 0xFFFFFFFD, <<2 → 0xFFFFFFF4
        //   target = 0x08 + 8 + 0xFFFFFFF4 = 0x04 ✓
        let program: Vec<u8> = [
            0xE3A00000u32.to_le_bytes(), // MOV R0, #0
            0xE2800001u32.to_le_bytes(), // ADD R0, R0, #1
            0xEAFFFFFDu32.to_le_bytes(), // B back to 0x04
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #0
        assert_eq!(cpu.regs.read(0), 0);

        cpu.step(); // ADD R0, R0, #1 → R0 = 1
        assert_eq!(cpu.regs.read(0), 1);

        cpu.step(); // B back to 0x04
        assert_eq!(cpu.regs.pc(), 0x04, "PC should loop back to 0x04");

        cpu.step(); // ADD R0, R0, #1 → R0 = 2
        assert_eq!(cpu.regs.read(0), 2);
    }

    // ── Condition code tests ──────────────────────────────────────────

    #[test]
    fn test_conditional_execution() {
        // MOV R0, #5     → E3A00005  (AL)
        // CMP R0, #5     → E3500005  (AL, sets Z=1)
        // MOVEQ R1, #99  → 03A01063  (EQ — executes because Z=1)
        // MOVNE R2, #77  → 13A0204D  (NE — skipped because Z=1)
        let program: Vec<u8> = [
            0xE3A00005u32.to_le_bytes(), // MOV R0, #5
            0xE3500005u32.to_le_bytes(), // CMP R0, #5
            0x03A01063u32.to_le_bytes(), // MOVEQ R1, #99
            0x13A0204Du32.to_le_bytes(), // MOVNE R2, #77
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV
        cpu.step(); // CMP → Z=1
        cpu.step(); // MOVEQ R1, #99 → executes (Z=1)
        cpu.step(); // MOVNE R2, #77 → skipped (Z=1, NE needs Z=0)

        assert_eq!(cpu.regs.read(1), 99, "R1 should be 99 (EQ condition met)");
        assert_eq!(cpu.regs.read(2), 0, "R2 should be 0 (NE condition NOT met)");
    }

    // ── Barrel shifter tests ──────────────────────────────────────────

    #[test]
    fn test_shift_lsl() {
        // MOV R1, #3    → E3A01003
        // MOV R0, R1, LSL #2 → E1A00101
        //   bits: cond=AL 000 opcode=1101(MOV) S=0 Rn=0 Rd=0 shift_amount=00010 type=00(LSL) 0 Rm=0001
        //   = E | 1A0 | 0 | 1 | 0 | 1
        //   = 0xE1A00101
        //   R0 = 3 << 2 = 12
        let program: Vec<u8> = [
            0xE3A01003u32.to_le_bytes(), // MOV R1, #3
            0xE1A00101u32.to_le_bytes(), // MOV R0, R1, LSL #2
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R1, #3
        cpu.step(); // MOV R0, R1, LSL #2
        assert_eq!(cpu.regs.read(0), 12, "3 << 2 = 12");
    }

    #[test]
    fn test_shift_lsr() {
        // MOV R1, #32   → E3A01020
        // MOV R0, R1, LSR #3 → E1A001A1
        //   shift_amount=00011 type=01(LSR) 0 Rm=R1
        //   R0 = 32 >> 3 = 4
        let program: Vec<u8> = [
            0xE3A01020u32.to_le_bytes(), // MOV R1, #32
            0xE1A001A1u32.to_le_bytes(), // MOV R0, R1, LSR #3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();
        assert_eq!(cpu.regs.read(0), 4, "32 >> 3 = 4");
    }

    #[test]
    fn test_add_with_shift() {
        // R1 = 10, R2 = 3
        // ADD R0, R1, R2, LSL #1 → R0 = 10 + (3 << 1) = 16
        // E0810082
        //   cond=AL 000 opcode=0100(ADD) S=0 Rn=R1 Rd=R0 shift=00001 type=00(LSL) 0 Rm=R2
        let program: Vec<u8> = [
            0xE3A0100Au32.to_le_bytes(), // MOV R1, #10
            0xE3A02003u32.to_le_bytes(), // MOV R2, #3
            0xE0810082u32.to_le_bytes(), // ADD R0, R1, R2, LSL #1
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R1, #10
        cpu.step(); // MOV R2, #3
        cpu.step(); // ADD R0, R1, R2, LSL #1
        assert_eq!(cpu.regs.read(0), 16, "10 + (3 << 1) = 16");
    }

    // ── Load/Store tests ──────────────────────────────────────────────

    #[test]
    fn test_basic_str_ldr() {
        // STR R0, [R1]  — store R0 at address in R1
        // LDR R2, [R1]  — load from address in R1 into R2
        //
        // STR R0, [R1, #0] → E5810000
        //   cond=AL 01 I=0 P=1 U=1 B=0 W=0 L=0 Rn=R1 Rd=R0 offset=0
        // LDR R2, [R1, #0] → E5912000
        //   cond=AL 01 I=0 P=1 U=1 B=0 W=0 L=1 Rn=R1 Rd=R2 offset=0
        let program: Vec<u8> = [
            0xE3A000FFu32.to_le_bytes(), // MOV R0, #255
            0xE3A01C01u32.to_le_bytes(), // MOV R1, #256 (0x100)
            0xE5810000u32.to_le_bytes(), // STR R0, [R1]
            0xE5912000u32.to_le_bytes(), // LDR R2, [R1]
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #255
        cpu.step(); // MOV R1, #256
        cpu.step(); // STR R0, [R1]

        // Verify memory was written
        assert_eq!(cpu.mmu.read_u32(0x100), 255, "Memory at 0x100 should be 255");

        cpu.step(); // LDR R2, [R1]
        assert_eq!(cpu.regs.read(2), 255, "R2 should be 255 after LDR");
    }

    #[test]
    fn test_str_pre_indexed_writeback() {
        // STR R0, [R1, #4]! — store R0 at R1+4, then R1 = R1+4
        //
        // E5A10004:
        //   cond=AL 01 I=0 P=1 U=1 B=0 W=1 L=0 Rn=R1 Rd=R0 offset=4
        let program: Vec<u8> = [
            0xE3A0002Au32.to_le_bytes(), // MOV R0, #42
            0xE3A01C01u32.to_le_bytes(), // MOV R1, #256 (0x100)
            0xE5A10004u32.to_le_bytes(), // STR R0, [R1, #4]!
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #42
        cpu.step(); // MOV R1, #256
        cpu.step(); // STR R0, [R1, #4]!

        assert_eq!(cpu.mmu.read_u32(0x104), 42, "Memory at 0x104 should be 42");
        assert_eq!(cpu.regs.read(1), 0x104, "R1 should be updated to 0x104 (writeback)");
    }

    #[test]
    fn test_ldrb_strb() {
        // STRB R0, [R1] — store low byte of R0
        // LDRB R2, [R1] — load byte into R2
        //
        // STRB R0, [R1, #0] → E5C10000
        //   cond=AL 01 I=0 P=1 U=1 B=1 W=0 L=0 Rn=R1 Rd=R0 offset=0
        // LDRB R2, [R1, #0] → E5D12000
        //   cond=AL 01 I=0 P=1 U=1 B=1 W=0 L=1 Rn=R1 Rd=R2 offset=0
        let program: Vec<u8> = [
            0xE3A000FFu32.to_le_bytes(), // MOV R0, #255
            0xE3A01C02u32.to_le_bytes(), // MOV R1, #512 (0x200)
            0xE5C10000u32.to_le_bytes(), // STRB R0, [R1]
            0xE5D12000u32.to_le_bytes(), // LDRB R2, [R1]
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #255
        cpu.step(); // MOV R1, #512
        cpu.step(); // STRB R0, [R1]

        assert_eq!(cpu.mmu.read_u8(0x200), 0xFF, "Byte at 0x200 should be 0xFF");
        // Only 1 byte written — next byte should be 0
        assert_eq!(cpu.mmu.read_u8(0x201), 0x00);

        cpu.step(); // LDRB R2, [R1]
        assert_eq!(cpu.regs.read(2), 0xFF, "R2 should be 0xFF after LDRB");
    }

    // ── LDM/STM (block data transfer) tests ───────────────────────────

    #[test]
    fn test_push_pop_stack() {
        // STMDB R13!, {R0, R1}  (PUSH R0, R1)
        //   cond=AL 100 P=1 U=0 S=0 W=1 L=0 Rn=R13 reg_list=0x0003
        //   = 0xE92D0003
        //
        // LDMIA R13!, {R2, R3}  (POP into R2, R3)
        //   cond=AL 100 P=0 U=1 S=0 W=1 L=1 Rn=R13 reg_list=0x000C
        //   = 0xE8BD000C
        let program: Vec<u8> = [
            0xE3A000AAu32.to_le_bytes(), // MOV R0, #0xAA
            0xE3A010BBu32.to_le_bytes(), // MOV R1, #0xBB
            0xE92D0003u32.to_le_bytes(), // STMDB R13!, {R0, R1}  (PUSH)
            0xE8BD000Cu32.to_le_bytes(), // LDMIA R13!, {R2, R3}  (POP)
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.regs.set_sp(0x1000); // Set SP (within 4KB test RAM)

        cpu.step(); // MOV R0, #0xAA
        cpu.step(); // MOV R1, #0xBB

        assert_eq!(cpu.regs.read(0), 0xAA);
        assert_eq!(cpu.regs.read(1), 0xBB);

        cpu.step(); // STMDB R13!, {R0, R1} — PUSH

        // SP should decrement by 8 (2 registers × 4 bytes)
        assert_eq!(cpu.regs.sp(), 0x1000 - 8, "SP should decrement by 8 after PUSH");
        // Memory: R0 at lower addr, R1 at higher (lowest-numbered reg at lowest addr)
        assert_eq!(cpu.mmu.read_u32(0x0FF8), 0xAA, "R0 value at SP");
        assert_eq!(cpu.mmu.read_u32(0x0FFC), 0xBB, "R1 value at SP+4");

        cpu.step(); // LDMIA R13!, {R2, R3} — POP

        // SP should be back to original
        assert_eq!(cpu.regs.sp(), 0x1000, "SP should be restored after POP");
        // R2 gets the value that was R0, R3 gets the value that was R1
        assert_eq!(cpu.regs.read(2), 0xAA, "R2 should be 0xAA (popped R0's value)");
        assert_eq!(cpu.regs.read(3), 0xBB, "R3 should be 0xBB (popped R1's value)");
    }

    #[test]
    fn test_stm_ldm_multiple() {
        // Store 4 registers, load them back into different registers
        // STMIA R5, {R0-R3}  (no writeback)
        //   cond=AL 100 P=0 U=1 S=0 W=0 L=0 Rn=R5 reg_list=0x000F
        //   = 0xE885000F
        // LDMIA R5, {R4, R6, R7, R8}  (no writeback)
        //   cond=AL 100 P=0 U=1 S=0 W=0 L=1 Rn=R5 reg_list=0x01D0
        //   = 0xE89501D0
        let program: Vec<u8> = [
            0xE3A0000Au32.to_le_bytes(), // MOV R0, #10
            0xE3A01014u32.to_le_bytes(), // MOV R1, #20
            0xE3A0201Eu32.to_le_bytes(), // MOV R2, #30
            0xE3A03028u32.to_le_bytes(), // MOV R3, #40
            0xE3A05C02u32.to_le_bytes(), // MOV R5, #0x200
            0xE885000Fu32.to_le_bytes(), // STMIA R5, {R0-R3}
            0xE89501D0u32.to_le_bytes(), // LDMIA R5, {R4, R6, R7, R8}
        ].concat();

        let mut cpu = cpu_with_program(&program);
        for _ in 0..7 { cpu.step(); }

        // R4 gets value from addr 0x200 (was R0 = 10)
        assert_eq!(cpu.regs.read(4), 10);
        // R6 gets value from addr 0x204 (was R1 = 20)
        assert_eq!(cpu.regs.read(6), 20);
        // R7 gets value from addr 0x208 (was R2 = 30)
        assert_eq!(cpu.regs.read(7), 30);
        // R8 gets value from addr 0x20C (was R3 = 40)
        assert_eq!(cpu.regs.read(8), 40);
    }

    // ── Multiply tests ────────────────────────────────────────────────

    #[test]
    fn test_mul() {
        // MUL R0, R1, R2  (R0 = R1 * R2 = 5 * 6 = 30)
        // ARM encoding: cond | 000000 | A=0 | S=0 | Rd | 0000 | Rs | 1001 | Rm
        //   Rd=R0, Rs=R2, Rm=R1
        //   = 0xE0000291
        let program: Vec<u8> = [
            0xE3A01005u32.to_le_bytes(), // MOV R1, #5
            0xE3A02006u32.to_le_bytes(), // MOV R2, #6
            0xE0000291u32.to_le_bytes(), // MUL R0, R1, R2
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R1, #5
        cpu.step(); // MOV R2, #6
        cpu.step(); // MUL R0, R1, R2
        assert_eq!(cpu.regs.read(0), 30, "5 * 6 = 30");
    }

    #[test]
    fn test_mla() {
        // MLA R0, R1, R2, R3  (R0 = R1 * R2 + R3 = 5 * 6 + 10 = 40)
        // ARM encoding: cond | 000000 | A=1 | S=0 | Rd | Rn | Rs | 1001 | Rm
        //   Rd=R0, Rn=R3, Rs=R2, Rm=R1
        //   = 0xE0203291
        let program: Vec<u8> = [
            0xE3A01005u32.to_le_bytes(), // MOV R1, #5
            0xE3A02006u32.to_le_bytes(), // MOV R2, #6
            0xE3A0300Au32.to_le_bytes(), // MOV R3, #10
            0xE0203291u32.to_le_bytes(), // MLA R0, R1, R2, R3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R1, #5
        cpu.step(); // MOV R2, #6
        cpu.step(); // MOV R3, #10
        cpu.step(); // MLA R0, R1, R2, R3
        assert_eq!(cpu.regs.read(0), 40, "5 * 6 + 10 = 40");
    }

    #[test]
    fn test_umull() {
        // UMULL R0, R1, R2, R3  → {R1,R0} = R2 * R3 (unsigned 64-bit)
        // ARM encoding: cond | 00001 | U=0 | A=0 | S=0 | RdHi | RdLo | Rs | 1001 | Rm
        //   RdHi=R1, RdLo=R0, Rs=R3, Rm=R2
        //   = 0xE0810392
        // R2 = 0xFFFFFFFF, R3 = 3 → result = 0x2_FFFFFFFD
        let program: Vec<u8> = [
            0xE3E02000u32.to_le_bytes(), // MVN R2, #0 → R2 = 0xFFFFFFFF
            0xE3A03003u32.to_le_bytes(), // MOV R3, #3
            0xE0810392u32.to_le_bytes(), // UMULL R0, R1, R2, R3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MVN R2 → 0xFFFFFFFF
        cpu.step(); // MOV R3, #3
        cpu.step(); // UMULL R0, R1, R2, R3
        // 0xFFFFFFFF * 3 = 0x2_FFFFFFFD
        assert_eq!(cpu.regs.read(0), 0xFFFFFFFD, "UMULL lo = 0xFFFFFFFD");
        assert_eq!(cpu.regs.read(1), 0x00000002, "UMULL hi = 0x00000002");
    }

    #[test]
    fn test_umull_simple() {
        // UMULL R0, R1, R2, R3  → {R1,R0} = R2 * R3
        // R2 = 7, R3 = 8 → result = 56 (fits in low word)
        let program: Vec<u8> = [
            0xE3A02007u32.to_le_bytes(), // MOV R2, #7
            0xE3A03008u32.to_le_bytes(), // MOV R3, #8
            0xE0810392u32.to_le_bytes(), // UMULL R0, R1, R2, R3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); cpu.step(); cpu.step();
        assert_eq!(cpu.regs.read(0), 56, "UMULL 7*8 lo = 56");
        assert_eq!(cpu.regs.read(1), 0,  "UMULL 7*8 hi = 0");
    }

    #[test]
    fn test_smull() {
        // SMULL R0, R1, R2, R3  → {R1,R0} = R2 * R3 (signed 64-bit)
        // ARM encoding: U=1, A=0 → bits[22:21] = 10
        //   = 0xE0C10392
        // R2 = -5 (0xFFFFFFFB), R3 = 3 → result = -15 (0xFFFFFFFF_FFFFFFF1)
        let program: Vec<u8> = [
            0xE3E02004u32.to_le_bytes(), // MVN R2, #4 → R2 = -5
            0xE3A03003u32.to_le_bytes(), // MOV R3, #3
            0xE0C10392u32.to_le_bytes(), // SMULL R0, R1, R2, R3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); cpu.step(); cpu.step();
        assert_eq!(cpu.regs.read(0), 0xFFFFFFF1, "SMULL -5*3 lo = 0xFFFFFFF1");
        assert_eq!(cpu.regs.read(1), 0xFFFFFFFF, "SMULL -5*3 hi = 0xFFFFFFFF");
    }

    #[test]
    fn test_umlal() {
        // UMLAL R0, R1, R2, R3  → {R1,R0} += R2 * R3 (unsigned 64-bit accumulate)
        // ARM encoding: U=0, A=1 → bits[22:21] = 01
        //   = 0xE0A10392
        // Initial: R0=100, R1=0, R2=10, R3=5 → 100 + 50 = 150
        let program: Vec<u8> = [
            0xE3A00064u32.to_le_bytes(), // MOV R0, #100
            0xE3A01000u32.to_le_bytes(), // MOV R1, #0
            0xE3A0200Au32.to_le_bytes(), // MOV R2, #10
            0xE3A03005u32.to_le_bytes(), // MOV R3, #5
            0xE0A10392u32.to_le_bytes(), // UMLAL R0, R1, R2, R3
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); cpu.step(); cpu.step(); cpu.step(); cpu.step();
        assert_eq!(cpu.regs.read(0), 150, "UMLAL 100 + 10*5 lo = 150");
        assert_eq!(cpu.regs.read(1), 0,   "UMLAL 100 + 10*5 hi = 0");
    }

    // ── BX tests ─────────────────────────────────────────────────────

    #[test]
    fn test_bx_to_thumb() {
        // Set R0 = 0x101 (LSB set → switch to Thumb)
        // BX R0 → PC = 0x100, T flag set
        // BX R0 = 0xE12FFF10
        let program: Vec<u8> = [
            0xE3A00F40u32.to_le_bytes(), // MOV R0, #256 (0x100)
            0xE2800001u32.to_le_bytes(), // ADD R0, R0, #1  → R0 = 0x101
            0xE12FFF10u32.to_le_bytes(), // BX R0
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #256
        cpu.step(); // ADD R0, R0, #1 → R0 = 0x101
        cpu.step(); // BX R0

        assert_eq!(cpu.regs.pc(), 0x100, "PC should be 0x100 (LSB cleared)");
        assert!(cpu.regs.is_thumb(), "T flag should be set (switched to Thumb mode)");
    }

    #[test]
    fn test_bx_stay_arm() {
        // Set R0 = 0x100 (LSB clear → stay ARM)
        // BX R0 → PC = 0x100, T flag clear
        let program: Vec<u8> = [
            0xE3A00F40u32.to_le_bytes(), // MOV R0, #256 (0x100)
            0xE12FFF10u32.to_le_bytes(), // BX R0
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #256
        cpu.step(); // BX R0

        assert_eq!(cpu.regs.pc(), 0x100, "PC should be 0x100");
        assert!(!cpu.regs.is_thumb(), "T flag should be clear (staying ARM)");
    }

    // ── SWI tests ─────────────────────────────────────────────────────

    #[test]
    fn test_swi_exception() {
        // SWI #0x42  (syscall 0x42)
        // ARM encoding: cond=AL | 1111 | imm24=0x000042
        //   = 0xEF000042
        let program: Vec<u8> = [
            0xE3A00005u32.to_le_bytes(), // MOV R0, #5  (at addr 0x00)
            0xEF000042u32.to_le_bytes(), // SWI #0x42   (at addr 0x04)
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #5

        // Before SWI: mode should be User (0x10)
        assert_eq!(cpu.regs.cpu_mode(), 0x10, "Should be in User mode before SWI");

        cpu.step(); // SWI #0x42

        // After SWI:
        // 1. Mode should be Supervisor (0x13)
        assert_eq!(cpu.regs.cpu_mode(), 0x13, "Should switch to Supervisor mode");
        // 2. LR should point to the instruction after SWI (0x04 + 4 = 0x08)
        assert_eq!(cpu.regs.lr(), 0x08, "LR should be return address (next instr)");
        // 3. IRQ should be disabled
        assert!(cpu.regs.irq_disabled(), "IRQ should be disabled");
        // 4. T flag should be clear (ARM mode)
        assert!(!cpu.regs.is_thumb(), "Should be in ARM mode");
        // 5. PC should be at SWI vector (0x08)
        assert_eq!(cpu.regs.pc(), 0x08, "PC should jump to SWI vector 0x08");
    }

    #[test]
    fn test_swi_preserves_spsr() {
        // Verify that the original CPSR is saved into SPSR_svc
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(), // MOV R0, #1
            0xE3500001u32.to_le_bytes(), // CMP R0, #1  (sets Z flag)
            0xEF000001u32.to_le_bytes(), // SWI #1
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #1
        cpu.step(); // CMP R0, #1 → sets Z flag

        // Capture CPSR before SWI (should have Z flag set + User mode)
        let cpsr_before = cpu.regs.cpsr();
        assert!(cpu.regs.flag_z(), "Z flag should be set before SWI");

        cpu.step(); // SWI #1

        // SPSR_svc should contain the pre-SWI CPSR
        assert_eq!(cpu.regs.spsr_svc(), cpsr_before, "SPSR_svc should preserve original CPSR");
        // Current CPSR should be different (SVC mode, IRQ disabled)
        assert_ne!(cpu.regs.cpsr(), cpsr_before, "Current CPSR should differ after SWI");
        assert_eq!(cpu.regs.cpu_mode(), 0x13, "Now in SVC mode");
    }

    #[test]
    fn test_bios_sys_write() {
        // Setup a sys_write (0x04) SWI
        // R0 = 1 (stdout)
        // R1 = 0x200 (string pointer)
        // R2 = 5 ("Hello" length)
        let program: Vec<u8> = [
            0xE3A00001u32.to_le_bytes(), // MOV R0, #1
            0xE3A01C02u32.to_le_bytes(), // MOV R1, #0x200
            0xE3A02005u32.to_le_bytes(), // MOV R2, #5
            0xEF000004u32.to_le_bytes(), // SWI #4
        ].concat();

        let mut cpu = cpu_with_program(&program);
        
        // Write "Hello" to RAM at 0x200
        cpu.mmu.write_u8(0x200, b'H');
        cpu.mmu.write_u8(0x201, b'e');
        cpu.mmu.write_u8(0x202, b'l');
        cpu.mmu.write_u8(0x203, b'l');
        cpu.mmu.write_u8(0x204, b'o');

        // Step through MOVs
        cpu.step(); // MOV R0
        cpu.step(); // MOV R1
        cpu.step(); // MOV R2

        // Step SWI — this will set PC to 0x08, mode to SVC
        let cpsr_before = cpu.regs.cpsr();
        cpu.step();
        assert_eq!(cpu.regs.pc(), 0x08, "PC should be at SWI vector");
        assert_eq!(cpu.regs.cpu_mode(), 0x13, "Should be in SVC mode");

        // Now step again — this should trigger handle_bios_syscall()
        cpu.step();

        // 1. R0 should contain the bytes written (5)
        assert_eq!(cpu.regs.read(0), 5, "R0 should contain bytes written");
        // 2. CPSR should be restored to pre-SWI state (User mode)
        assert_eq!(cpu.regs.cpsr(), cpsr_before, "CPSR should be restored");
        // 3. PC should be restored to next instruction (0x10)
        assert_eq!(cpu.regs.pc(), 0x10, "PC should return from exception");
    }

    #[test]
    fn test_semihosting_swi_write0_bypasses_exception() {
        let program: Vec<u8> = [
            0xE3A00004u32.to_le_bytes(), // MOV R0, #4 (SYS_WRITE0)
            0xE3A01C02u32.to_le_bytes(), // MOV R1, #0x200
            0xEF123456u32.to_le_bytes(), // SWI 0x123456 (semihosting)
            0xE1A00000u32.to_le_bytes(), // NOP
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.mmu.write_u8(0x200, b'O');
        cpu.mmu.write_u8(0x201, b'K');
        cpu.mmu.write_u8(0x202, 0);

        cpu.step(); // MOV R0
        cpu.step(); // MOV R1

        let cpsr_before = cpu.regs.cpsr();
        cpu.step(); // semihosting SWI

        assert_eq!(cpu.regs.cpu_mode(), 0x10, "Semihosting SWI should not switch to SVC mode");
        assert_eq!(cpu.regs.cpsr(), cpsr_before, "Semihosting SWI should not alter CPSR");
        assert_eq!(cpu.regs.pc(), 0x0C, "PC should continue to next instruction without vector jump");
    }

    #[test]
    fn test_semihosting_swi_exit_halts_cpu() {
        let program: Vec<u8> = [
            0xE3A00017u32.to_le_bytes(), // MOV R0, #0x17 (SYS_EXIT)
            0xE3A01001u32.to_le_bytes(), // MOV R1, #1 (exit reason)
            0xEF123456u32.to_le_bytes(), // SWI 0x123456
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step();
        cpu.step();

        assert!(!cpu.halted, "CPU should still be running before SYS_EXIT");
        cpu.step();

        assert!(cpu.halted, "SYS_EXIT should halt CPU");
        assert_eq!(cpu.regs.cpu_mode(), 0x10, "Semihosting SYS_EXIT should not switch to SVC mode");
        assert_eq!(cpu.regs.pc(), 0x0C, "PC should advance past SWI instruction");
    }

    // ── BLX tests ────────────────────────────────────────────────────

    #[test]
    fn test_blx_register() {
        // BLX R0: branch to R0, save return addr in LR, switch mode if LSB=1
        // BLX R0 = 0xE12FFF30
        let program: Vec<u8> = [
            0xE3A00F40u32.to_le_bytes(), // MOV R0, #256 (0x100)
            0xE2800001u32.to_le_bytes(), // ADD R0, R0, #1 → R0 = 0x101
            0xE12FFF30u32.to_le_bytes(), // BLX R0
        ].concat();

        let mut cpu = cpu_with_program(&program);
        cpu.step(); // MOV R0, #256
        cpu.step(); // ADD R0, R0, #1 → R0 = 0x101

        let pc_before_blx = cpu.regs.pc(); // PC = 0x08 (addr of BLX = 0x08, after advance)
        cpu.step(); // BLX R0

        // PC should jump to 0x100 (LSB cleared)
        assert_eq!(cpu.regs.pc(), 0x100, "PC should be 0x100");
        // T flag should be set (Thumb mode, because R0 had LSB=1)
        assert!(cpu.regs.is_thumb(), "T flag should be set");
        // LR should contain the return address (next instruction after BLX)
        // BLX was at addr 0x08, so return = 0x08 + 4 = 0x0C
        assert_eq!(cpu.regs.lr(), pc_before_blx.wrapping_add(4), "LR should be return address");
    }

    // ── Halfword transfer tests ─────────────────────────────────────

    #[test]
    fn test_strh_stores_halfword() {
        // STRH R0, [R1, #0]  (0xE1C100B0)
        let program: Vec<u8> = [0xE1C100B0u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(0, 0xBEEF); // value to store
        cpu.regs.write(1, 0x200);  // base address
        
        cpu.step(); // Execute STRH

        assert_eq!(cpu.mmu.read_u16(0x200), 0xBEEF, "Halfword should be stored");
        assert_eq!(cpu.mmu.read_u8(0x202), 0, "Byte at +2 should be zero");
    }

    #[test]
    fn test_ldrsh_sign_extends() {
        // LDRSH R2, [R1, #0] (0xE1D120F0)
        let program: Vec<u8> = [0xE1D120F0u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(1, 0x200); // base address
        cpu.mmu.write_u16(0x200, 0xFF80); // pre-load 0xFF80 (-128)

        cpu.step(); // Execute LDRSH

        // 0xFF80 as i16 = -128, sign-extended to 32 bits = 0xFFFFFF80
        assert_eq!(cpu.regs.read(2), 0xFFFF_FF80, "LDRSH should sign-extend 0xFF80 to 0xFFFFFF80");
    }

    #[test]
    fn test_ldrh_zero_extends() {
        // LDRH R2, [R1, #0] (0xE1D120B0)
        let program: Vec<u8> = [0xE1D120B0u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(1, 0x200); // base address
        cpu.mmu.write_u16(0x200, 0xFF80); // pre-load

        cpu.step(); // Execute LDRH

        assert_eq!(cpu.regs.read(2), 0x0000_FF80, "LDRH should zero-extend 0xFF80");
    }

    #[test]
    fn test_ldrsb_sign_extends() {
        // LDRSB R2, [R1, #0] (0xE1D120D0)
        let program: Vec<u8> = [0xE1D120D0u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(1, 0x200); // base address
        cpu.mmu.write_u8(0x200, 0x80); // pre-load unsigned 0x80 (-128)

        cpu.step(); // Execute LDRSB

        assert_eq!(cpu.regs.read(2), 0xFFFF_FF80, "LDRSB should sign-extend 0x80 to 0xFFFFFF80");
    }

    // ── Thumb tests ───────────────────────────────────────────────────

    #[test]
    fn test_thumb_basic_branch() {
        // Thumb B +0: encoding 0xE000 → top 5 bits = 11100, offset11 = 0
        // Target = PC_fetch(0) + 4 + (0 << 1) = 4
        // 0xE000 in little-endian = [0x00, 0xE0]
        // 0xE7FE in little-endian = [0xFE, 0xE7] (B -2, infinite loop)
        let mut cpu = cpu_with_program(&[0x00, 0xE0, 0xFE, 0xE7]);
        cpu.regs.set_thumb(true);

        cpu.step(); // Execute B +0 at addr 0 → target = 0 + 4 + 0 = 4
        assert_eq!(cpu.regs.pc(), 4, "B +0 should set PC to fetch_addr(0) + 4");
    }

    #[test]
    fn test_thumb_branch_backward() {
        // Place two instructions:
        //   0x0000: B +0 (0xE000) — jumps to addr 4
        //   0x0002: NOP placeholder
        //   0x0004: B -4 (0xE7FD) — jumps back to addr 2
        //   offset11 = 0x7FD = -3, (-3 << 1) = -6, target = 4 + 4 - 6 = 2
        let mut cpu = cpu_with_program(&[0x00, 0xE0, 0x00, 0x00, 0xFD, 0xE7]);
        cpu.regs.set_thumb(true);

        cpu.step(); // Execute B +0 at addr 0 → PC = 4
        assert_eq!(cpu.regs.pc(), 4);

        cpu.step(); // Execute B -4 at addr 4 → target = 4 + 4 - 6 = 2
        assert_eq!(cpu.regs.pc(), 2, "Backward branch should jump to addr 2");
    }

    #[test]
    fn test_thumb_alu_and() {
        // Set up R0 = 0xFF, R1 = 0x0F, then execute Thumb AND R0, R1
        // AND R0, R1: format 010000 0000 001 000 = 0x4008
        let mut cpu = cpu_with_program(&[0x08, 0x40]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xFF);
        cpu.regs.write(1, 0x0F);

        cpu.step();
        assert_eq!(cpu.regs.read(0), 0x0F, "AND 0xFF, 0x0F = 0x0F");
        assert!(!cpu.regs.flag_z());
        assert!(!cpu.regs.flag_n());
    }

    #[test]
    fn test_thumb_alu_eor() {
        // EOR R0, R1: format 010000 0001 001 000 = 0x4048
        let mut cpu = cpu_with_program(&[0x48, 0x40]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xFF);
        cpu.regs.write(1, 0xFF);

        cpu.step();
        assert_eq!(cpu.regs.read(0), 0, "EOR 0xFF, 0xFF = 0");
        assert!(cpu.regs.flag_z(), "Z flag should be set for zero result");
    }

    #[test]
    fn test_thumb_alu_orr() {
        // ORR R0, R1: format 010000 1100 001 000 = 0x4308
        let mut cpu = cpu_with_program(&[0x08, 0x43]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xF0);
        cpu.regs.write(1, 0x0F);

        cpu.step();
        assert_eq!(cpu.regs.read(0), 0xFF, "ORR 0xF0, 0x0F = 0xFF");
    }

    #[test]
    fn test_thumb_alu_mvn() {
        // MVN R0, R1: format 010000 1111 001 000 = 0x43C8
        let mut cpu = cpu_with_program(&[0xC8, 0x43]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(1, 0x00000000);

        cpu.step();
        assert_eq!(cpu.regs.read(0), 0xFFFFFFFF, "MVN 0 = 0xFFFFFFFF");
        assert!(cpu.regs.flag_n(), "N flag should be set for negative result");
    }

    #[test]
    fn test_thumb_alu_cmp() {
        // CMP R0, R1: format 010000 1010 001 000 = 0x4288
        let mut cpu = cpu_with_program(&[0x88, 0x42]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 5);
        cpu.regs.write(1, 5);

        cpu.step();
        assert!(cpu.regs.flag_z(), "CMP 5, 5 should set Z flag");
        assert!(cpu.regs.flag_c(), "CMP equal should set C flag (no borrow)");
        assert!(!cpu.regs.flag_v(), "CMP equal should clear V flag");
    }

    #[test]
    fn test_thumb_alu_tst() {
        // TST R0, R1: format 010000 1000 001 000 = 0x4208
        let mut cpu = cpu_with_program(&[0x08, 0x42]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xF0);
        cpu.regs.write(1, 0x0F);

        cpu.step();
        assert!(cpu.regs.flag_z(), "TST 0xF0, 0x0F should be zero");
        // R0 should be unchanged (TST doesn't store)
        assert_eq!(cpu.regs.read(0), 0xF0);
    }

    #[test]
    fn test_thumb_imm_alu() {
        // MOV R0, #10 = 0x200A
        // ADD R0, #5  = 0x3005
        // SUB R0, #2  = 0x3802
        // CMP R0, #13 = 0x280D
        let mut cpu = cpu_with_program(&[
            0x0A, 0x20, // MOV R0, #10
            0x05, 0x30, // ADD R0, #5
            0x02, 0x38, // SUB R0, #2
            0x0D, 0x28, // CMP R0, #13
        ]);
        cpu.regs.set_thumb(true);

        cpu.step(); // MOV R0, #10
        assert_eq!(cpu.regs.read(0), 10);

        cpu.step(); // ADD R0, #5 → 15
        assert_eq!(cpu.regs.read(0), 15);

        cpu.step(); // SUB R0, #2 → 13
        assert_eq!(cpu.regs.read(0), 13);

        cpu.step(); // CMP R0, #13 → equal
        assert_eq!(cpu.regs.read(0), 13, "CMP should not modify Rd");
        assert!(cpu.regs.flag_z(), "CMP 13, 13 should set Z flag");
        assert!(!cpu.regs.flag_n(), "CMP 13, 13 should clear N flag");
    }

    #[test]
    fn test_thumb_cond_branch() {
        // MOV R0, #5  = 0x2005
        // CMP R0, #5  = 0x2805
        // BEQ +2      = 0xD001 (cond=0x0=EQ, offset=1, 1<<1=+2 bytes)
        // MOV R1, #1  = 0x2101 (should be skipped)
        // MOV R2, #2  = 0x2202 (branch lands here)
        let mut cpu = cpu_with_program(&[
            0x05, 0x20, // 0x0000: MOV R0, #5
            0x05, 0x28, // 0x0002: CMP R0, #5
            0x01, 0xD0, // 0x0004: BEQ +2 → target = 4 + 4 + 2 = 10
            0x01, 0x21, // 0x0006: MOV R1, #1 (skipped)
            0x02, 0x22, // 0x0008: MOV R2, #2 (skipped)
            0x03, 0x23, // 0x000A: MOV R3, #3 (branch target)
        ]);
        cpu.regs.set_thumb(true);

        cpu.step(); // MOV R0, #5
        assert_eq!(cpu.regs.read(0), 5);

        cpu.step(); // CMP R0, #5 → Z=true
        assert!(cpu.regs.flag_z());

        cpu.step(); // BEQ +2 → branch taken, PC = 10
        assert_eq!(cpu.regs.pc(), 10, "BEQ should branch to addr 10");

        cpu.step(); // MOV R3, #3 (at addr 10)
        assert_eq!(cpu.regs.read(3), 3, "Should execute instruction at branch target");
        assert_eq!(cpu.regs.read(1), 0, "R1 should be 0 — MOV R1,#1 was skipped");
    }

    #[test]
    fn test_thumb_ldr_str_imm() {
        // STR R0, [R1, #4]: 011 0 0 00001 001 000 = 0x6048
        //   B=0 (word), L=0 (store), imm5=1, Rn=1, Rd=0 → offset = 1*4 = 4
        // LDR R0, [R1, #4]: 011 0 1 00001 001 000 = 0x6848
        //   B=0 (word), L=1 (load), imm5=1, Rn=1, Rd=0 → offset = 1*4 = 4
        let mut cpu = cpu_with_program(&[
            0x48, 0x60, // STR R0, [R1, #4]
            0x48, 0x68, // LDR R0, [R1, #4]
        ]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xDEADBEEF);
        cpu.regs.write(1, 0x200);

        cpu.step(); // STR R0, [R1, #4] → write 0xDEADBEEF to addr 0x204
        assert_eq!(cpu.mmu.read_u32(0x204), 0xDEADBEEF, "STR should write to [R1+4]");

        cpu.regs.write(0, 0); // Clear R0
        cpu.step(); // LDR R0, [R1, #4] → read from addr 0x204
        assert_eq!(cpu.regs.read(0), 0xDEADBEEF, "LDR should load from [R1+4]");
    }

    #[test]
    fn test_thumb_push_pop() {
        // PUSH {R0, R1} = 0xB403  (1011 0 10 0 00000011)
        // POP  {R2, R3} = 0xBC0C  (1011 1 10 0 00001100)
        let mut cpu = cpu_with_program(&[
            0x03, 0xB4, // PUSH {R0, R1}
            0x0C, 0xBC, // POP  {R2, R3}
        ]);
        cpu.regs.set_thumb(true);
        cpu.regs.set_sp(0x1000);
        cpu.regs.write(0, 10);
        cpu.regs.write(1, 20);

        cpu.step(); // PUSH {R0, R1} — STMDB SP!, {R0, R1}
        assert_eq!(cpu.regs.sp(), 0x0FF8, "SP should decrement by 8 (2 registers)");
        assert_eq!(cpu.mmu.read_u32(0x0FF8), 10, "R0 at lowest address");
        assert_eq!(cpu.mmu.read_u32(0x0FFC), 20, "R1 at next address");

        cpu.regs.write(0, 0); // Clear R0
        cpu.regs.write(1, 0); // Clear R1

        cpu.step(); // POP {R2, R3} — LDMIA SP!, {R2, R3}
        assert_eq!(cpu.regs.read(2), 10, "R2 should get value originally in R0");
        assert_eq!(cpu.regs.read(3), 20, "R3 should get value originally in R1");
        assert_eq!(cpu.regs.sp(), 0x1000, "SP should be restored to original");
    }

    #[test]
    fn test_thumb_sp_relative_ldr_str() {
        // STR R0, [SP, #4]: 1001 0 000 00000001 = 0x9001
        // LDR R0, [SP, #4]: 1001 1 000 00000001 = 0x9801
        let mut cpu = cpu_with_program(&[
            0x01, 0x90, // STR R0, [SP, #4]
            0x01, 0x98, // LDR R0, [SP, #4]
        ]);
        cpu.regs.set_thumb(true);
        cpu.regs.set_sp(0x200);
        cpu.regs.write(0, 0xCAFEBABE);

        cpu.step(); // STR R0, [SP, #4]
        assert_eq!(cpu.mmu.read_u32(0x204), 0xCAFEBABE, "STR should write to [SP+4]");

        cpu.regs.write(0, 0); // Clear R0
        cpu.step(); // LDR R0, [SP, #4]
        assert_eq!(cpu.regs.read(0), 0xCAFEBABE, "LDR should load from [SP+4]");
    }

    #[test]
    fn test_thumb_ldr_str_reg_and_halfword() {
        // Part 1: Format 8 register-offset halfword
        // STRH R0, [R1, R2]:  0101 000 Rm Rn Rd → op=0b100 → 0101 100 010 001 000 = 0x5288
        //   bits: 0101 1 00 010 001 000 = 0x5248
        //   Actually: top=0101, op[11:9]=100, Rm=010, Rn=001, Rd=000
        //   15..10 = 010110, 9..6 = 0010, 5..3 = 001, 2..0 = 000
        //   0101 100 010 001 000 = 0x5A48  wait let me recalculate
        //
        // Encoding: [15:12]=0101, [11:9]=op, [8:6]=Rm, [5:3]=Rn, [2:0]=Rd
        // STRH R0, [R1, R2]: op=100, Rm=R2(010), Rn=R1(001), Rd=R0(000)
        //   0101 100 010 001 000 = 0b0101_1000_1000_1000 = 0x5288
        //   Let me be precise: 0101 100 010 001 000
        //   0101 = 5, 1000 = 8, 1000 = 8, 1000... wait
        //   bit15=0 bit14=1 bit13=0 bit12=1 bit11=1 bit10=0 bit9=0 bit8=0 bit7=1 bit6=0 bit5=0 bit4=0 bit3=1 bit2=0 bit1=0 bit0=0
        //   Nope. Let me just lay it out:
        //   [15:12] = 0101
        //   [11:9]  = 100  (op for STRH)
        //   [8:6]   = 010  (Rm = R2)
        //   [5:3]   = 001  (Rn = R1)
        //   [2:0]   = 000  (Rd = R0)
        //   = 0101_100_010_001_000 = 0b0101100010001000 = 0x5888
        //   Hmm: 0101 1000 1000 1000 = 0x5888
        //
        // LDRSH R3, [R1, R2]: op=111, Rm=R2(010), Rn=R1(001), Rd=R3(011)
        //   [15:12] = 0101
        //   [11:9]  = 111
        //   [8:6]   = 010
        //   [5:3]   = 001
        //   [2:0]   = 011
        //   = 0101_111_010_001_011 = 0b0101111010001011 = 0x5E8B
        //
        // Part 2: Format 10 halfword immediate offset
        // STRH R0, [R1, #2]: L=0, imm5=1 (offset=1*2=2), Rn=R1, Rd=R0
        //   [15:12]=1000, [11]=0, [10:6]=00001, [5:3]=001, [2:0]=000
        //   = 1000_0_00001_001_000 = 0b1000000001001000 = 0x8048
        //
        // LDRH R4, [R1, #2]: L=1, imm5=1 (offset=1*2=2), Rn=R1, Rd=R4
        //   [15:12]=1000, [11]=1, [10:6]=00001, [5:3]=001, [2:0]=100
        //   = 1000_1_00001_001_100 = 0b1000100001001100 = 0x884C

        let mut cpu = cpu_with_program(&[
            0x88, 0x58, // STRH R0, [R1, R2]   — 0x5888
            0x8B, 0x5E, // LDRSH R3, [R1, R2]  — 0x5E8B
            0x48, 0x80, // STRH R0, [R1, #2]   — 0x8048
            0x4C, 0x88, // LDRH R4, [R1, #2]   — 0x884C
        ]);
        cpu.regs.set_thumb(true);
        cpu.regs.write(0, 0xFF80); // value to store (halfword = 0xFF80, sign-extends to negative)
        cpu.regs.write(1, 0x100);  // base address
        cpu.regs.write(2, 4);      // offset register

        // Step 1: STRH R0, [R1, R2] — store 0xFF80 at address 0x104
        cpu.step();
        assert_eq!(cpu.mmu.read_u16(0x104), 0xFF80, "STRH reg should write halfword to [R1+R2]");

        // Step 2: LDRSH R3, [R1, R2] — load from 0x104, sign-extend 0xFF80 → 0xFFFFFF80
        cpu.step();
        assert_eq!(cpu.regs.read(3), 0xFFFFFF80, "LDRSH should sign-extend 0xFF80");

        // Step 3: STRH R0, [R1, #2] — store 0xFF80 at address 0x102
        cpu.step();
        assert_eq!(cpu.mmu.read_u16(0x102), 0xFF80, "STRH imm should write halfword to [R1+2]");

        // Step 4: LDRH R4, [R1, #2] — load from 0x102, zero-extend → 0x0000FF80
        cpu.step();
        assert_eq!(cpu.regs.read(4), 0xFF80, "LDRH imm should zero-extend 0xFF80");
    }

    #[test]
    fn test_thumb_format_1_2_alu() {
        // MOV R1, #10:       Format 3 MOV: 0010 0 001 00001010 = 0x210A
        // ADD R0, R1, #5:    Format 2 ADD imm: 00011 1 0 101 001 000 = 0x1D48
        //   op=3, i=1, sub=0, imm3=5(101), Rn=R1(001), Rd=R0(000)
        // LSL R2, R0, #1:    Format 1 LSL: 00000 00001 000 010 = 0x0042
        //   op=0, shift_amount=1(00001), Rm=R0(000), Rd=R2(010)
        let mut cpu = cpu_with_program(&[
            0x0A, 0x21, // MOV R1, #10    — 0x210A
            0x48, 0x1D, // ADD R0, R1, #5 — 0x1D48
            0x42, 0x00, // LSL R2, R0, #1 — 0x0042
        ]);
        cpu.regs.set_thumb(true);

        cpu.step(); // MOV R1, #10
        assert_eq!(cpu.regs.read(1), 10, "MOV R1, #10");

        cpu.step(); // ADD R0, R1, #5
        assert_eq!(cpu.regs.read(0), 15, "ADD R0, R1, #5 should give 15");

        cpu.step(); // LSL R2, R0, #1
        assert_eq!(cpu.regs.read(2), 30, "LSL R2, R0, #1 should give 30");
    }

    #[test]
    fn test_thumb_bl_long_branch() {
        // BL with offset: Prefix 0xF000 (offset_hi = 0), Suffix 0xF804 (offset_lo = 4)
        // Target = (PC+4 + 0<<12) + (4<<1) = 0x1004 + 8 = 0x100C
        let mut cpu = Cpu::new(8192); // Need >0x1000 bytes of RAM
        cpu.load_program(0x1000, &[
            0x00, 0xF0, // Prefix: 0xF000
            0x04, 0xF8, // Suffix: 0xF804
        ]);
        cpu.regs.set_thumb(true);
        cpu.regs.set_pc(0x1000);

        cpu.step(); // Execute Prefix — sets LR to intermediate target
        assert_eq!(cpu.regs.lr(), 0x1004, "Prefix should set LR to PC+4 + (0<<12)");

        cpu.step(); // Execute Suffix — jumps to target, saves return address
        assert_eq!(cpu.regs.pc(), 0x100C, "BL target should be 0x100C");
        assert_eq!(cpu.regs.lr(), 0x1005, "LR should be return addr 0x1004 | 1 for Thumb");
    }

    // ── UMULL division-by-reciprocal test (timer % 200) ───────────────

    #[test]
    fn test_umull_modulo_200() {
        // Reproduces the exact GCC timer%200 sequence from input_test.elf
        // We set R10=450 and R3=magic, then run the exact instructions
        let mut cpu = Cpu::new(65536); // 64KB RAM (need address 0x8000+)
        cpu.reset();

        // Manually set registers
        cpu.regs.write(10, 450);           // sl = timer = 450
        cpu.regs.write(3, 0x51EB851F);     // magic reciprocal for /200

        // Load the exact instruction sequence into RAM at 0x8000
        let instrs: Vec<u32> = vec![
            0xE083239A, // UMULL R2, R3, R10, R3  → {R3,R2} = R10 * R3
            0xE1A03323, // LSR R3, R3, #6          → quotient = hi >> 6
            0xE0833103, // ADD R3, R3, R3, LSL #2  → r3 *= 5
            0xE0833103, // ADD R3, R3, R3, LSL #2  → r3 *= 25 total
            0xE04A3183, // SUB R3, R10, R3, LSL #3 → r3 = timer - q*200
        ];
        for (i, &instr) in instrs.iter().enumerate() {
            let addr = 0x8000 + (i as u32) * 4;
            cpu.mmu.write_u32(addr, instr);
        }
        cpu.regs.set_pc(0x8000);

        // Verify UMULL
        cpu.step();
        let product: u64 = 450u64 * 0x51EB851Fu64;
        assert_eq!(cpu.regs.read(2), product as u32, "UMULL lo");
        assert_eq!(cpu.regs.read(3), (product >> 32) as u32, "UMULL hi");

        cpu.step(); // LSR
        cpu.step(); // ADD *5
        cpu.step(); // ADD *25
        cpu.step(); // SUB → remainder
        assert_eq!(cpu.regs.read(3), 50, "450 % 200 should be 50");
    }

    #[test]
    fn test_clrex_is_nop() {
        // CLREX → F57FF01F (unconditional barrier space; must not LDR into PC)
        let program: Vec<u8> = [
            0xF57FF01Fu32.to_le_bytes(),
            0xE3A00001u32.to_le_bytes(), // MOV R0, #1
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.step();
        assert_eq!(cpu.regs.pc(), 4, "CLREX should fall through");
        cpu.step();
        assert_eq!(cpu.regs.read(0), 1);
    }

    #[test]
    fn test_cp15_mrc_mcr() {
        // MRC p15,0,R0,c0,c0,0  -> 0xEE100A10 (read MIDR)
        // MOV R1,#1             -> 0xE3A01001
        // MCR p15,0,R1,c1,c0,0  -> 0xEE011A10 (write SCTLR)
        let program: Vec<u8> = [
            0xEE100A10u32.to_le_bytes(),
            0xE3A01001u32.to_le_bytes(),
            0xEE011A10u32.to_le_bytes(),
        ]
        .concat();

        let mut cpu = cpu_with_program(&program);

        cpu.step();
        assert_eq!(cpu.regs.read(0), 0x410F_C090);

        cpu.step();
        assert_eq!(cpu.regs.read(1), 0x1);

        cpu.step();
        assert_eq!(cpu.cp15.c1_sctlr, 0x1);
    }

    #[test]
    fn test_mrs_msr_cpsr_control_fields() {
        // MRS R2, CPSR        -> 0xE10F2000
        // ORR R2, R2, #0xC0   -> 0xE38220C0
        // MSR CPSR_c, R2      -> 0xE121F002
        let program: Vec<u8> = [
            0xE10F2000u32.to_le_bytes(),
            0xE38220C0u32.to_le_bytes(),
            0xE121F002u32.to_le_bytes(),
        ]
        .concat();

        let mut cpu = cpu_with_program(&program);
        cpu.regs.set_cpsr(MODE_SVC); // control field is privileged-only
        cpu.hle_bios_enabled = false; // PC 0x08 in SVC would hit the HLE SWI hook
        cpu.step();
        cpu.step();
        cpu.step();

        assert_eq!(cpu.regs.cpsr() & 0xC0, 0xC0, "MSR CPSR_c should set IRQ/FIQ mask bits");
    }

    #[test]
    fn test_mrc_to_pc_updates_flags_not_pc() {
        let mut cpu = Cpu::new(1024);
        cpu.regs.set_pc(0x8000);
        cpu.regs.set_cpsr(0x13); // SVC, flags clear
        // MRC p15, 0, pc, c7, c14, 3  — encoding 0xee17ff7e (bit4=1, Rd=15)
        // c7 read returns 0 → NZCV stay 0; PC must not become 0
        let instr = 0xee17ff7e;
        // Manually run the coproc path via step with the instruction in memory
        cpu.mmu.write_u32(0x8000, instr);
        cpu.mmu.write_u32(0x8004, 0xe1a00000); // NOP (mov r0,r0)
        assert!(cpu.step());
        assert_ne!(cpu.regs.pc(), 0, "MRC to R15 must not jump to 0");
        assert!(cpu.regs.pc() == 0x8004 || cpu.regs.pc() == 0x8008);
        assert!(cpu.low_pc_from.is_none());
    }

    #[test]
    fn test_mmu_section_translation() {
        let mut cpu = Cpu::new(2 * 1024 * 1024); // 2 MB RAM

        // TTBR0 points to first-level translation table at 64 KB
        cpu.cp15.c2_ttbr0 = 0x0001_0000;

        // VA 0x8000_0000 uses first-level index 0x800
        let desc_addr = 0x0001_0000 + (0x800 * 4);

        // Section descriptor: map VA section 0x8000_0000 -> PA section 0x0010_0000
        cpu.mmu.write_u32(desc_addr, 0x0010_0002);

        // Enable MMU (SCTLR.M = bit 0)
        cpu.cp15.c1_sctlr = 1;

        assert_eq!(cpu.translate_address(0x8000_0004), 0x0010_0004);

        cpu.write_mem_u32(0x8000_0004, 0xCAFE_BABE);
        assert_eq!(cpu.mmu.read_u32(0x0010_0004), 0xCAFE_BABE);
    }

    #[test]
    fn test_mmu_xn_small_page_and_large_page() {
        let mut cpu = Cpu::new(8 * 1024 * 1024);
        cpu.cp15.c2_ttbr0 = 0x0002_0000;
        cpu.mmu.write_u32(0x0002_0000 + 0x2000, 0x0003_0001); // VA 0x8000_0000 → L2 @ 0x30000
        // Small page with XN (bits[1:0] = 0b11) for VA page 1 → PA 0x0050_1000
        cpu.mmu.write_u32(0x0003_0004, 0x0050_1003);
        // Large page (64 KB, bits[1:0] = 0b01) for VA pages 0x10..0x1F → PA 0x0060_0000
        for i in 0x10..0x20u32 {
            cpu.mmu.write_u32(0x0003_0000 + i * 4, 0x0060_0001);
        }
        cpu.cp15.c1_sctlr = 1;
        assert_eq!(cpu.translate_address(0x8000_1234), 0x0050_1234);
        assert_eq!(cpu.translate_address(0x8001_ABCD), 0x0060_ABCD);
        assert_eq!(cpu.abort_count, 0);
    }

    #[test]
    fn test_mmu_supersection_and_ttbr1_split() {
        let mut cpu = Cpu::new(8 * 1024 * 1024);
        cpu.cp15.c2_ttbr0 = 0x0002_0000;
        cpu.cp15.c2_ttbr1 = 0x0004_0000;
        cpu.cp15.c2_ttbcr = 1; // VA >= 0x8000_0000 uses TTBR1
        // TTBR1 table: supersection for VA 0xC000_0000 → PA 0x0100_0000 (16 MB),
        // replicated across its 16 L1 entries as the architecture requires.
        for i in 0xC00..0xC10u32 {
            cpu.mmu.write_u32(0x0004_0000 + i * 4, 0x0104_0002);
        }
        // TTBR0 table: section VA 0x0010_0000 → PA 0x0030_0000
        cpu.mmu.write_u32(0x0002_0000 + 4, 0x0030_0002);
        cpu.cp15.c1_sctlr = 1;
        assert_eq!(cpu.translate_address(0xC012_3456), 0x0112_3456);
        assert_eq!(cpu.translate_address(0x0010_0010), 0x0030_0010);
    }

    #[test]
    fn test_ldrex_strex_pair() {
        // R1 = 0x100; LDREX R2,[R1]; ADD R2,R2,#1; STREX R0,R2,[R1]; STREX R3,R2,[R1]
        let program: Vec<u8> = [
            0xE3A01C01u32.to_le_bytes(), // MOV R1, #0x100
            0xE1912F9Fu32.to_le_bytes(), // LDREX R2, [R1]
            0xE2822001u32.to_le_bytes(), // ADD R2, R2, #1
            0xE1810F92u32.to_le_bytes(), // STREX R0, R2, [R1]
            0xE1813F92u32.to_le_bytes(), // STREX R3, R2, [R1] (monitor now clear)
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.mmu.write_u32(0x100, 41);
        for _ in 0..5 {
            cpu.step();
        }
        assert_eq!(cpu.mmu.read_u32(0x100), 42);
        assert_eq!(cpu.regs.read(0), 0, "first STREX succeeds");
        assert_eq!(cpu.regs.read(3), 1, "second STREX fails without monitor");
    }

    #[test]
    fn test_clrex_breaks_exclusive() {
        let program: Vec<u8> = [
            0xE3A01C01u32.to_le_bytes(), // MOV R1, #0x100
            0xE1912F9Fu32.to_le_bytes(), // LDREX R2, [R1]
            0xF57FF01Fu32.to_le_bytes(), // CLREX
            0xE1810F92u32.to_le_bytes(), // STREX R0, R2, [R1]
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        for _ in 0..4 {
            cpu.step();
        }
        assert_eq!(cpu.regs.read(0), 1);
    }

    #[test]
    fn test_ldrd_strd() {
        // MOV R1,#0x200; LDRD R2,R3,[R1]; STRD R2,R3,[R1,#8]
        let program: Vec<u8> = [
            0xE3A01C02u32.to_le_bytes(), // MOV R1, #0x200
            0xE1C120D0u32.to_le_bytes(), // LDRD R2, R3, [R1]
            0xE1C120F8u32.to_le_bytes(), // STRD R2, R3, [R1, #8]
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.mmu.write_u32(0x200, 0x1111_2222);
        cpu.mmu.write_u32(0x204, 0x3333_4444);
        for _ in 0..3 {
            cpu.step();
        }
        assert_eq!(cpu.regs.read(2), 0x1111_2222);
        assert_eq!(cpu.regs.read(3), 0x3333_4444);
        assert_eq!(cpu.mmu.read_u32(0x200), 0x1111_2222, "LDRD must not write memory");
        assert_eq!(cpu.mmu.read_u32(0x208), 0x1111_2222);
        assert_eq!(cpu.mmu.read_u32(0x20C), 0x3333_4444);
    }

    #[test]
    fn test_swp_exchanges() {
        let program: Vec<u8> = [
            0xE3A01C01u32.to_le_bytes(), // MOV R1, #0x100
            0xE3A03007u32.to_le_bytes(), // MOV R3, #7
            0xE1012093u32.to_le_bytes(), // SWP R2, R3, [R1]
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.mmu.write_u32(0x100, 99);
        for _ in 0..3 {
            cpu.step();
        }
        assert_eq!(cpu.regs.read(2), 99);
        assert_eq!(cpu.mmu.read_u32(0x100), 7);
    }

    #[test]
    fn test_pld_is_hint_not_load() {
        // MOV R1,#0x100; PLD [R1] (F5D1F000) must not load into PC
        let program: Vec<u8> = [
            0xE3A01C01u32.to_le_bytes(),
            0xF5D1F000u32.to_le_bytes(),
            0xE3A00005u32.to_le_bytes(), // MOV R0, #5
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.mmu.write_u32(0x100, 0xDEAD_BEEF);
        for _ in 0..3 {
            cpu.step();
        }
        assert_eq!(cpu.regs.pc(), 12);
        assert_eq!(cpu.regs.read(0), 5);
    }

    #[test]
    fn test_cps_masks_and_unmasks_irq() {
        let program: Vec<u8> = [
            0xF10C0080u32.to_le_bytes(), // CPSID i
            0xF1080080u32.to_le_bytes(), // CPSIE i
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.set_cpsr(MODE_SVC);
        cpu.step();
        assert_ne!(cpu.regs.cpsr() & 0x80, 0, "CPSID i sets I");
        cpu.step();
        assert_eq!(cpu.regs.cpsr() & 0x80, 0, "CPSIE i clears I");
        assert_eq!(cpu.regs.cpu_mode(), MODE_SVC);
    }

    #[test]
    fn test_blx_immediate_switches_to_thumb() {
        // BLX #+8 with H=1 → target = 0 + 8 + 8 + 2 = 0x12, Thumb, LR = 4
        let program = 0xFB000002u32.to_le_bytes();
        let mut cpu = cpu_with_program(&program);
        cpu.step();
        assert_eq!(cpu.regs.pc(), 0x12);
        assert!(cpu.regs.is_thumb());
        assert_eq!(cpu.regs.lr(), 4);
    }

    #[test]
    fn test_msr_immediate_switches_mode_with_banked_sp() {
        // Linux cpu_init(): msr cpsr_c,#0xd2 (IRQ); mov sp,#0x400; msr cpsr_c,#0xd3 (SVC)
        let program: Vec<u8> = [
            0xE321F0D2u32.to_le_bytes(),
            0xE3A0DB01u32.to_le_bytes(), // MOV SP, #0x400
            0xE321F0D3u32.to_le_bytes(),
            0xE320F003u32.to_le_bytes(), // WFI (MSR hint space) must be a no-op
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        cpu.hle_bios_enabled = false;
        cpu.regs.set_cpsr(0xD3);
        cpu.regs.set_sp(0x800);
        for _ in 0..2 {
            cpu.step();
        }
        assert_eq!(cpu.regs.cpu_mode(), MODE_IRQ);
        assert_eq!(cpu.regs.sp(), 0x400);
        cpu.step();
        assert_eq!(cpu.regs.cpu_mode(), MODE_SVC);
        assert_eq!(cpu.regs.sp(), 0x800, "SVC SP must survive the IRQ-mode write");
        let flags = cpu.regs.cpsr();
        cpu.step();
        assert_eq!(cpu.regs.cpsr(), flags);
    }

    #[test]
    fn test_mls_subtracts() {
        // MOV R1,#10; MOV R2,#6; MOV R3,#65; MLS R0,R1,R2,R3 → 65 - 60 = 5
        let program: Vec<u8> = [
            0xE3A0100Au32.to_le_bytes(),
            0xE3A02006u32.to_le_bytes(),
            0xE3A03041u32.to_le_bytes(),
            0xE0603291u32.to_le_bytes(),
        ]
        .concat();
        let mut cpu = cpu_with_program(&program);
        for _ in 0..4 {
            cpu.step();
        }
        assert_eq!(cpu.regs.read(0), 5);
    }

    #[test]
    fn test_umaal() {
        // R0=lo acc, R1=hi acc; UMAAL R0,R1,R2,R3 → R2*R3 + R0 + R1
        let program = 0xE0410392u32.to_le_bytes();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.write(0, 0xFFFF_FFFF);
        cpu.regs.write(1, 0xFFFF_FFFF);
        cpu.regs.write(2, 0xFFFF_FFFF);
        cpu.regs.write(3, 0xFFFF_FFFF);
        cpu.step();
        assert_eq!(cpu.regs.read(0), 0xFFFF_FFFF);
        assert_eq!(cpu.regs.read(1), 0xFFFF_FFFF);
    }

    #[test]
    fn test_goldfish_irq_entry_and_subs_pc_return() {
        let mut cpu = Cpu::new(0x10_0000);
        cpu.hle_bios_enabled = false;
        cpu.mmu.write_u32(0x18, 0xE25EF004); // IRQ vector: SUBS PC, LR, #4
        cpu.mmu.write_u32(0x100, 0xE3A00001); // MOV R0, #1
        cpu.mmu.write_u32(0x104, 0xE3A00002); // MOV R0, #2
        cpu.regs.set_cpsr(MODE_SVC);
        cpu.regs.set_pc(0x100);

        cpu.step();
        cpu.mmu.write_u32(0xFF00_0010, 3); // enable timer line
        cpu.mmu.write_u32(0xFF00_300C, 0);
        cpu.mmu.write_u32(0xFF00_3008, 0); // alarm already due

        cpu.step();
        assert_eq!(cpu.regs.pc(), 0x18);
        assert_eq!(cpu.regs.cpu_mode(), MODE_IRQ);
        assert_eq!(cpu.regs.lr(), 0x108, "LR_irq = next instruction + 4");

        cpu.mmu.write_u32(0xFF00_3010, 1); // CLEAR_INTERRUPT
        cpu.step();
        assert_eq!(cpu.regs.pc(), 0x104);
        assert_eq!(cpu.regs.cpu_mode(), MODE_SVC, "SUBS PC restores CPSR from SPSR");
        cpu.step();
        assert_eq!(cpu.regs.read(0), 2);
    }

    #[test]
    fn test_ldm_caret_with_pc_restores_cpsr() {
        // LDMIA SP!, {R0, PC}^
        let program = 0xE8FD8001u32.to_le_bytes();
        let mut cpu = cpu_with_program(&program);
        cpu.hle_bios_enabled = false;
        cpu.regs.set_cpsr(0xD2); // IRQ mode
        cpu.regs.set_spsr(MODE_IRQ, MODE_SVC);
        cpu.regs.set_sp(0x400);
        cpu.mmu.write_u32(0x400, 0xAB);
        cpu.mmu.write_u32(0x404, 0x200);
        cpu.step();
        assert_eq!(cpu.regs.cpu_mode(), MODE_SVC);
        assert_eq!(cpu.regs.pc(), 0x200);
        assert_eq!(cpu.regs.read(0), 0xAB);
    }

    #[test]
    fn test_stm_ldm_caret_use_user_bank() {
        // STMIA R0, {SP, LR}^ ; LDMIA R1, {SP, LR}^
        let program: Vec<u8> = [0xE8C06000u32.to_le_bytes(), 0xE8D16000u32.to_le_bytes()].concat();
        let mut cpu = cpu_with_program(&program);
        cpu.hle_bios_enabled = false;
        cpu.regs.set_cpsr(MODE_SYS);
        cpu.regs.set_sp(0x1234);
        cpu.regs.write(REG_LR, 0x5678);
        cpu.regs.set_cpsr(MODE_SVC);
        cpu.regs.set_sp(0x800);
        cpu.regs.write(0, 0x300);
        cpu.regs.write(1, 0x310);
        cpu.mmu.write_u32(0x310, 0xAAAA);
        cpu.mmu.write_u32(0x314, 0xBBBB);

        cpu.step();
        assert_eq!(cpu.mmu.read_u32(0x300), 0x1234);
        assert_eq!(cpu.mmu.read_u32(0x304), 0x5678);
        cpu.step();
        assert_eq!(cpu.regs.sp(), 0x800, "SVC SP untouched");

        cpu.regs.set_cpsr(MODE_SYS);
        assert_eq!(cpu.regs.sp(), 0xAAAA);
        assert_eq!(cpu.regs.read(REG_LR), 0xBBBB);
    }

    #[test]
    fn test_signed_64bit_compare_loop_exits() {
        // Kernel loop: ldrd r2,[sp,#8]; cmp r2,r8; sbcs r3,r3,r9; bge out; ...
        let program: Vec<u8> = [
            0xE1CD20D8u32, // LDRD R2, R3, [SP, #8]
            0xE1520008,    // CMP R2, R8
            0xE0D33009,    // SBCS R3, R3, R9
            0xAA000003,    // BGE +20 (to 0x20)
            0xE1B090C9,    // MOVS R9, R9, ASR #1
            0xE1A08068,    // MOV R8, R8, RRX
            0xE2855001,    // ADD R5, R5, #1
            0xEAFFFFF7,    // B loop
            0xE1A00000,    // out: NOP
        ]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect();
        let mut cpu = cpu_with_program(&program);
        cpu.regs.set_sp(0x400);
        cpu.mmu.write_u32(0x408, 1);
        cpu.mmu.write_u32(0x40C, 0);
        cpu.regs.write(8, 0xFFFF_FFFF);
        cpu.regs.write(9, 0xFFFF_FFFF);
        for _ in 0..4 {
            cpu.step();
        }
        assert_eq!(cpu.regs.read(2), 1);
        assert_eq!(cpu.regs.read(3), 0);
        assert_eq!(cpu.regs.pc(), 0x20, "1 >= -1 (signed 64-bit) must exit the loop");
    }

    #[test]
    fn test_cp15_cortex_a9_ids() {
        let mut cpu = Cpu::new(4096);
        assert_eq!(cpu.cp15.read_register(0, 1, 0, 4) & 0xF, 3, "ID_MMFR0 must report VMSAv7");
        cpu.cp15.write_register(13, 0, 0, 3, 0xDEAD_0000);
        assert_eq!(cpu.cp15.read_register(13, 0, 0, 3), 0xDEAD_0000);
        assert!(cpu.cp15.unimplemented.is_empty());
    }

    #[test]
    fn test_mmu_oob_ttbr_identity_maps() {
        let mut cpu = Cpu::new(1024 * 1024);
        cpu.cp15.c1_sctlr = 1;
        cpu.cp15.c2_ttbr0 = 0xffff_c000; // outside RAM — goldfish zImage did this
        assert_eq!(cpu.translate_address(0x0001_0000), 0x0001_0000);
        assert_eq!(cpu.abort_count, 0);
    }

    #[test]
    fn test_mmu_coarse_page_translation() {
        let mut cpu = Cpu::new(8 * 1024 * 1024); // 8 MB RAM to cover 0x0050_1000

        // L1 translation table base
        cpu.cp15.c2_ttbr0 = 0x0002_0000;

        // L1 Coarse Table Descriptor for VA section 0x8000_0000 -> L2 table at 0x0003_0000
        cpu.mmu.write_u32(0x0002_0000 + 0x2000, 0x0003_0001);

        // L2 Small Page Descriptor for VA page index 0x1 -> PA 0x0050_1000
        cpu.mmu.write_u32(0x0003_0004, 0x0050_1002);

        // Enable MMU
        cpu.cp15.c1_sctlr = 1;

        assert_eq!(cpu.translate_address(0x8000_1004), 0x0050_1004);

        cpu.write_mem_u32(0x8000_1004, 0xCAFE_BABE);
        assert_eq!(cpu.mmu.read_u32(0x0050_1004), 0xCAFE_BABE);
    }

    #[test]
    fn test_boot_linux_atags() {
        let mut cpu = Cpu::new(16 * 1024 * 1024);
        let dummy_kernel = [0x00, 0x00, 0xA0, 0xE3]; // MOV R0, #0

        cpu.boot_linux(&dummy_kernel, None, 0x0183);

        assert_eq!(cpu.regs.read(0), 0);
        assert_eq!(cpu.regs.read(1), 0x0183);
        assert_eq!(cpu.regs.read(2), 0x100);
        assert_eq!(cpu.regs.pc(), 0x0001_0000);
        assert_eq!(cpu.regs.cpu_mode(), 0x13);
        assert!(cpu.regs.irq_disabled());
        assert!(!cpu.regs.is_thumb());

        assert_eq!(cpu.mmu.read_u32(0x100), 2);
        assert_eq!(cpu.mmu.read_u32(0x10C), 0x5441_0002);
        assert_eq!(cpu.mmu.read_u32(0x110), 16 * 1024 * 1024);
        assert_eq!(cpu.mmu.read_u32(0x118), 20); // ATAG_CMDLINE size words
        assert_eq!(cpu.mmu.read_u32(0x11C), 0x5441_0009); // ATAG_CMDLINE tag
    }

    #[test]
    fn test_boot_linux_atag_initrd2() {
        let mut cpu = Cpu::new(16 * 1024 * 1024);
        let dummy_kernel = [0x00, 0x00, 0xA0, 0xE3]; // MOV R0, #0
        let initrd = [0x11, 0x22, 0x33, 0x44];

        cpu.boot_linux(&dummy_kernel, Some(&initrd), 0x0183);

        assert_eq!(cpu.mmu.read_u32(0x118), 4); // ATAG_INITRD2 size words
        assert_eq!(cpu.mmu.read_u32(0x11C), 0x5442_0005); // ATAG_INITRD2 tag
        assert_eq!(cpu.mmu.read_u32(0x120), 0x0080_0000); // initrd base
        assert_eq!(cpu.mmu.read_u32(0x124), 4); // initrd size
        assert_eq!(cpu.mmu.read_u32(0x0080_0000), 0x4433_2211); // initrd copied to RAM
        assert_eq!(cpu.mmu.read_u32(0x128), 20); // ATAG_CMDLINE follows INITRD2
        assert_eq!(cpu.mmu.read_u32(0x12C), 0x5441_0009);
    }

    #[test]
    fn test_fetch_fault_does_not_skip_abort_vector_entry() {
        let mut cpu = Cpu::new(16 * 1024 * 1024);

        // Enable MMU with an empty translation table to force a translation fault on fetch.
        cpu.cp15.c1_sctlr = 1;
        cpu.cp15.c2_ttbr0 = 0x0002_0000;

        cpu.regs.set_pc(0x8000_0000);

        // One step should take a Prefetch Abort and land exactly on vector 0x0C,
        // not 0x10 (which would indicate PC was incorrectly advanced post-fault).
        assert!(cpu.step());
        assert_eq!(cpu.regs.pc(), 0x0000_000C);
        assert_eq!(cpu.regs.cpu_mode(), 0x17); // Abort mode
        assert_eq!(cpu.regs.lr(), 0x8000_0004);
        assert_eq!(cpu.cp15.c6_ifar, 0x8000_0000);
    }

