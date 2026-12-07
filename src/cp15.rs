#[derive(Debug, Default)]
pub struct Cp15 {
    pub c0_midr: u32,
    pub c0_csselr: u32,
    pub c1_sctlr: u32,
    pub c1_actlr: u32,
    pub c1_cpacr: u32,
    pub c2_ttbr0: u32,
    pub c2_ttbr1: u32,
    pub c2_ttbcr: u32,
    pub c3_dacr: u32,
    pub c5_dfsr: u32,
    pub c5_ifsr: u32,
    pub c6_dfar: u32,
    pub c6_ifar: u32,
    pub c10_prrr: u32,
    pub c10_nmrr: u32,
    pub c12_vbar: u32,
    pub c13_contextidr: u32,
    /// User read/write thread ID (TPIDRURW).
    pub c13_tpidrurw: u32,
    /// User read-only thread ID (TPIDRURO) — Android bionic's TLS pointer.
    pub c13_tpidruro: u32,
    pub c13_tpidrprw: u32,
    /// Distinct unimplemented accesses seen: (is_write, crn, crm, opc1, opc2). Capped.
    pub unimplemented: Vec<(bool, u8, u8, u8, u8)>,
}

const UNIMPLEMENTED_CAP: usize = 64;

// Cortex-A9 r0p0 identification values (ARM DDI 0388).
const CTR: u32 = 0x8333_8003;
const MPIDR: u32 = 0x8000_0000;
const ID_PFR0: u32 = 0x0000_1031;
const ID_PFR1: u32 = 0x0000_0011;
const ID_DFR0: u32 = 0x0001_0444;
const ID_MMFR0: u32 = 0x0010_0103;
const ID_MMFR1: u32 = 0x2000_0000;
const ID_MMFR2: u32 = 0x0123_0000;
const ID_MMFR3: u32 = 0x0010_2111;
const ID_ISAR0: u32 = 0x0010_1111;
const ID_ISAR1: u32 = 0x1311_2111;
const ID_ISAR2: u32 = 0x2123_2041;
const ID_ISAR3: u32 = 0x1111_2131;
const ID_ISAR4: u32 = 0x0001_1142;
/// No caches are modeled; LoC = 0 makes set/way flush loops finish immediately.
const CLIDR: u32 = 0;

impl Cp15 {
    pub fn new() -> Self {
        Self {
            // Cortex-A9 MIDR — goldfish zImage proc_info matches 0x410fc090 / mask 0xff0ffff0.
            // ARM926 (0x41069265) fails __lookup_processor_type → __error_p halt.
            c0_midr: 0x410F_C090,
            // ARM926 reset-style control register value used by Linux early boot checks.
            c1_sctlr: 0x0000_0C12,
            ..Default::default()
        }
    }

    fn note_unimplemented(&mut self, is_write: bool, crn: usize, crm: usize, opc1: usize, opc2: usize) {
        let key = (is_write, crn as u8, crm as u8, opc1 as u8, opc2 as u8);
        if self.unimplemented.len() < UNIMPLEMENTED_CAP && !self.unimplemented.contains(&key) {
            self.unimplemented.push(key);
        }
    }

    pub fn read_register(&mut self, crn: usize, crm: usize, opc1: usize, opc2: usize) -> u32 {
        match (crn, crm, opc1, opc2) {
            (0, 0, 0, 0) => self.c0_midr,
            (0, 0, 0, 1) => CTR,
            (0, 0, 0, 2) | (0, 0, 0, 3) => 0, // TCMTR, TLBTR (unified TLB)
            (0, 0, 0, 5) => MPIDR,
            (0, 1, 0, 0) => ID_PFR0,
            (0, 1, 0, 1) => ID_PFR1,
            (0, 1, 0, 2) => ID_DFR0,
            (0, 1, 0, 3) => 0, // ID_AFR0
            (0, 1, 0, 4) => ID_MMFR0,
            (0, 1, 0, 5) => ID_MMFR1,
            (0, 1, 0, 6) => ID_MMFR2,
            (0, 1, 0, 7) => ID_MMFR3,
            (0, 2, 0, 0) => ID_ISAR0,
            (0, 2, 0, 1) => ID_ISAR1,
            (0, 2, 0, 2) => ID_ISAR2,
            (0, 2, 0, 3) => ID_ISAR3,
            (0, 2, 0, 4) => ID_ISAR4,
            (0, 2, 0, 5) => 0,
            (0, 0, 1, 0) => 0, // CCSIDR (no caches)
            (0, 0, 1, 1) => CLIDR,
            (0, 0, 1, 7) => 0, // AIDR
            (0, 0, 2, 0) => self.c0_csselr,
            (1, 0, 0, 0) => self.c1_sctlr,
            (1, 0, 0, 1) => self.c1_actlr,
            (1, 0, 0, 2) => self.c1_cpacr,
            (2, 0, 0, 0) => self.c2_ttbr0,
            (2, 0, 0, 1) => self.c2_ttbr1,
            (2, 0, 0, 2) => self.c2_ttbcr,
            (3, 0, 0, 0) => self.c3_dacr,
            (5, 0, 0, 0) => self.c5_dfsr,
            (5, 0, 0, 1) => self.c5_ifsr,
            (6, 0, 0, 0) => self.c6_dfar,
            (6, 0, 0, 2) => self.c6_ifar,
            // CP15 c7/c8 maintenance/status reads are modeled as benign zero (incl. PAR).
            (7, _, _, _) | (8, _, _, _) => 0,
            (10, 2, 0, 0) => self.c10_prrr,
            (10, 2, 0, 1) => self.c10_nmrr,
            (12, 0, 0, 0) => self.c12_vbar,
            (13, 0, 0, 0) => 0, // FCSEIDR (FCSE unused)
            (13, 0, 0, 1) => self.c13_contextidr,
            (13, 0, 0, 2) => self.c13_tpidrurw,
            (13, 0, 0, 3) => self.c13_tpidruro,
            (13, 0, 0, 4) => self.c13_tpidrprw,
            _ => {
                self.note_unimplemented(false, crn, crm, opc1, opc2);
                #[cfg(not(test))]
                {
                    crate::log(&format!(
                        "⚠️ Unimplemented CP15 read: CRn={}, CRm={}, opc1={}, opc2={}",
                        crn, crm, opc1, opc2
                    ));
                }
                0
            }
        }
    }

    pub fn write_register(&mut self, crn: usize, crm: usize, opc1: usize, opc2: usize, val: u32) {
        match (crn, crm, opc1, opc2) {
            (0, 0, 2, 0) => self.c0_csselr = val,
            (1, 0, 0, 0) => self.c1_sctlr = val,
            (1, 0, 0, 1) => self.c1_actlr = val,
            (1, 0, 0, 2) => self.c1_cpacr = val,
            (2, 0, 0, 0) => self.c2_ttbr0 = val,
            (2, 0, 0, 1) => self.c2_ttbr1 = val,
            (2, 0, 0, 2) => self.c2_ttbcr = val & 0x7,
            (3, 0, 0, 0) => self.c3_dacr = val,
            (5, 0, 0, 0) => self.c5_dfsr = val,
            (5, 0, 0, 1) => self.c5_ifsr = val,
            (6, 0, 0, 0) => self.c6_dfar = val,
            (6, 0, 0, 2) => self.c6_ifar = val,
            // CP15 c7/c8 maintenance operations (cache/TLB/BTB) are no-ops in this model.
            // Linux uses these during MMU enable/transition; treat them as supported.
            (7, _, _, _) | (8, _, _, _) => {}
            (10, 2, 0, 0) => self.c10_prrr = val,
            (10, 2, 0, 1) => self.c10_nmrr = val,
            (12, 0, 0, 0) => self.c12_vbar = val & !0x1F,
            (13, 0, 0, 0) => {}
            (13, 0, 0, 1) => self.c13_contextidr = val,
            (13, 0, 0, 2) => self.c13_tpidrurw = val,
            (13, 0, 0, 3) => self.c13_tpidruro = val,
            (13, 0, 0, 4) => self.c13_tpidrprw = val,
            _ => {
                self.note_unimplemented(true, crn, crm, opc1, opc2);
                #[cfg(not(test))]
                {
                    crate::log(&format!(
                        "⚠️ Unimplemented CP15 write: CRn={}, CRm={}, opc1={}, opc2={}, val={:#010X}",
                        crn, crm, opc1, opc2, val
                    ));
                }
            }
        }
    }
}
