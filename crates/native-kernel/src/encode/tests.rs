use super::*;

#[test]
fn high_register_and_trailing_immediate_fixup_bytes() {
    let bytes = vector(Vector::Add, 31, 17, Source::Reg(20), None, None).unwrap();
    assert_eq!(
        &bytes.data[..bytes.len],
        &[0x62, 0x21, 0x75, 0x40, 0xfe, 0xfc]
    );
    let bytes = vector(Vector::Ror, 31, 0, Source::Reg(17), None, Some(7)).unwrap();
    assert_eq!(
        &bytes.data[..bytes.len],
        &[0x62, 0xb1, 0x05, 0x40, 0x72, 0xc1, 7]
    );
    let mut bytes = [0_u8; 11];
    relative(&mut bytes, 6, 11, 100).unwrap();
    assert_eq!(&bytes[6..10], &89_i32.to_le_bytes());
    assert_eq!(bytes[10], 0);
    assert!(relative(&mut bytes, 6, 9, 0).is_none());
    assert!(relative(&mut bytes, 6, 11, usize::MAX).is_none());
}

#[test]
fn invalid_registers_and_masks_are_rejected() {
    use Vector::*;
    for form in [
        Add, Sub, Xor, And, Ror, Shr, Shl, Ternary, Load, Store, Broadcast, Compare, Zero,
    ] {
        assert!(vector(form, 32, 0, Source::Reg(0), None, None).is_none());
    }
    assert!(vector(Add, 0, 0, Source::Base(16, 0), None, None).is_none());
    assert!(vector(Compare, 0, 0, Source::Rip(0), Some(0), None).is_none());
    let bytes = vex(Vex::MaskOr, 7, 3, Source::Reg(5)).unwrap();
    assert_eq!(&bytes.data[..bytes.len], &[0xc5, 0xe4, 0x45, 0xfd]);
}

#[test]
fn mask_forms_reject_invalid_operands() {
    for form in [
        Vex::MaskOr,
        Vex::MaskToGpr,
        Vex::MaskTest,
        Vex::MaskLoad,
        Vex::MaskStore,
        Vex::Zero,
    ] {
        assert!(vex(form, 16, 0, Source::Reg(0)).is_none());
    }
}

fn memory(source: Source, width: &str) -> String {
    match source {
        Source::Reg(r) => format!("zmm{r}"),
        Source::Base(r, d) | Source::SplatBase(r, d) => {
            format!("{width} PTR [{}{d:+}]", gpr(r, true))
        }
        Source::Rip(d) | Source::SplatRip(d) => format!("{width} PTR [rip{d:+}]"),
    }
}
fn gpr(r: u8, wide: bool) -> String {
    let low = if wide {
        ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi"]
    } else {
        ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"]
    };
    if r < 8 {
        low[r as usize].into()
    } else {
        format!("r{r}{}", if wide { "" } else { "d" })
    }
}

fn disassemble(root: &std::path::Path, name: &str, text: &str) -> String {
    use std::{fs, process::Command};
    let source = root.join(format!("{name}.s"));
    let object = root.join(format!("{name}.o"));
    fs::write(&source, text).unwrap();
    let output = Command::new("as")
        .args(["--64", "-o"])
        .arg(&object)
        .arg(source)
        .output()
        .expect("GNU as is required; explicit external opt-out is documented");
    assert!(
        output.status.success(),
        "{}; artifacts: {}",
        String::from_utf8_lossy(&output.stderr),
        root.display()
    );
    let output = Command::new("objdump")
        .args(["-d", "-Mintel", "--insn-width=16"])
        .arg(object)
        .output()
        .expect("GNU objdump is required");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}
fn decoded(text: &str) -> Vec<(Vec<u8>, String)> {
    text.lines()
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let address = columns.next()?;
            if !address.trim_end().ends_with(':') {
                return None;
            }
            let bytes = columns.next()?;
            let operands = columns.next()?;
            Some((
                bytes
                    .split_whitespace()
                    .map(|v| u8::from_str_radix(v, 16).unwrap())
                    .collect(),
                operands.to_owned(),
            ))
        })
        .collect()
}
fn reference(cases: &[(String, Bytes)]) {
    use std::process::Command;
    if std::env::var_os("ERGODIS_SKIP_NATIVE_ENCODER_REFERENCE").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        use std::io::Write;
        writeln!(
            std::io::stderr(),
            "SKIP: GNU encoder reference explicitly disabled for external build"
        )
        .unwrap();
        return;
    }
    let output = Command::new("mktemp")
        .args(["-d", "--tmpdir", "native-encoder.XXXXXXXX"])
        .output()
        .expect("mktemp is required");
    assert!(output.status.success());
    let root = std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    let mut text = String::from(".intel_syntax noprefix\n.text\n");
    let mut raw = text.clone();
    for (i, (instruction, ours)) in cases.iter().enumerate() {
        text.push_str(&format!("case{i}:\n{instruction}\n"));
        raw.push_str(&format!(
            "case{i}:\n.byte {}\n",
            ours.data[..ours.len]
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    let expected = decoded(&disassemble(&root, "reference", &text));
    let actual = decoded(&disassemble(&root, "encoded", &raw));
    assert_eq!(expected.len(), cases.len());
    assert_eq!(actual.len(), cases.len());
    for (((assembly, ours), expected), actual) in cases.iter().zip(expected).zip(actual) {
        assert_eq!(
            &ours.data[..ours.len],
            expected.0,
            "{assembly}; artifacts: {}",
            root.display()
        );
        assert_eq!(actual, expected, "decoded operands/immediates: {assembly}");
        assert!(!actual.1.contains("(bad)") && !actual.1.contains(".byte"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn every_instruction_form_matches_gnu_reference() {
    use Vector::*;
    let mut cases = Vec::new();
    let mut push = |assembly: String, bytes: Option<Bytes>| {
        cases.push((
            assembly.clone(),
            bytes.unwrap_or_else(|| panic!("rejected {assembly}")),
        ))
    };
    // Cover every register extension, aliases, displacement transitions and imm8s.
    let sources: Vec<_> = (0..32)
        .map(Source::Reg)
        .chain([0, 4, 5, 12, 13, 15].into_iter().flat_map(|base| {
            [
                -8193,
                -8192,
                -129,
                -128,
                -64,
                -1,
                0,
                1,
                64,
                127,
                128,
                8128,
                8192,
                i32::MIN,
                i32::MAX,
            ]
            .into_iter()
            .map(move |d| Source::Base(base, d))
        }))
        .chain([
            Source::Rip(0),
            Source::Rip(-1),
            Source::Rip(i32::MIN),
            Source::Rip(i32::MAX),
        ])
        .collect();
    for dst in 0..32 {
        for a in [0, 7, 8, 15, 16, 23, 24, 31, dst] {
            for &source in &sources {
                for (form, name) in [
                    (Add, "vpaddd"),
                    (Sub, "vpsubd"),
                    (Xor, "vpxord"),
                    (And, "vpandd"),
                    (Ternary, "vpternlogd"),
                ] {
                    let imm = matches!(form, Ternary).then_some((dst * 8) ^ a);
                    let assembly = format!(
                        "{name} zmm{dst},zmm{a},{}{}",
                        memory(source, "ZMMWORD"),
                        imm.map_or(String::new(), |i| format!(",{i}"))
                    );
                    push(assembly, vector(form, dst, a, source, None, imm));
                }
            }
        }
        for &source in &sources {
            push(
                format!("vmovdqa32 zmm{dst},{}", memory(source, "ZMMWORD")),
                vector(Load, dst, 0, source, None, None),
            );
            if !matches!(source, Source::Reg(_)) {
                push(
                    format!("vmovdqa32 {},zmm{dst}", memory(source, "ZMMWORD")),
                    vector(Store, dst, 0, source, None, None),
                );
            }
            for (form, name) in [(Ror, "vprord"), (Shr, "vpsrld"), (Shl, "vpslld")] {
                for imm in [0, 1, 31, 32, 255] {
                    push(
                        format!("{name} zmm{dst},{},{imm}", memory(source, "ZMMWORD")),
                        vector(form, dst, 0, source, None, Some(imm)),
                    );
                }
            }
        }
        for r in 0..16 {
            push(
                format!("vpbroadcastd zmm{dst},{}", gpr(r, false)),
                vector(Broadcast, dst, 0, Source::Reg(r), None, None),
            );
        }
        push(
            format!("vpxord xmm{dst},xmm{dst},xmm{dst}"),
            vector(Zero, dst, dst, Source::Reg(dst), None, None),
        );
    }
    for imm in 0..=u8::MAX {
        push(
            format!("vpternlogd zmm31,zmm17,zmm31,{imm}"),
            vector(Ternary, 31, 17, Source::Reg(31), None, Some(imm)),
        );
    }
    for dst in 0..8 {
        for mask in 0..8 {
            for a in 0..32 {
                for source in [Source::Reg(a), Source::Reg(31 - a), Source::Rip(64)]
                    .into_iter()
                    .chain(
                        sources
                            .iter()
                            .copied()
                            .filter(|s| matches!(s, Source::Base(..))),
                    )
                {
                    let predicate = (mask != 0).then_some(mask);
                    push(
                        format!(
                            "vpcmpeqd k{dst}{},zmm{a},{}",
                            predicate.map_or(String::new(), |m| format!("{{k{m}}}")),
                            memory(source, "ZMMWORD")
                        ),
                        vector(Compare, dst, a, source, predicate, None),
                    );
                }
            }
            push(
                format!("korw k{dst},k{mask},k{}", 7 - mask),
                vex(Vex::MaskOr, dst, mask, Source::Reg(7 - mask)),
            );
            push(
                format!("kortestw k{dst},k{mask}"),
                vex(Vex::MaskTest, dst, 0, Source::Reg(mask)),
            );
        }
        for r in 0..16 {
            push(
                format!("kmovw {},k{dst}", gpr(r, false)),
                vex(Vex::MaskToGpr, r, 0, Source::Reg(dst)),
            );
        }
        for source in &sources {
            if matches!(source, Source::Reg(_)) {
                continue;
            }
            push(
                format!("kmovw k{dst},{}", memory(*source, "WORD")),
                vex(Vex::MaskLoad, dst, 0, *source),
            );
            push(
                format!("kmovw {},k{dst}", memory(*source, "WORD")),
                vex(Vex::MaskStore, dst, 0, *source),
            );
        }
    }
    for r in 0..16 {
        push(
            format!("vpxor xmm{r},xmm{r},xmm{r}"),
            vex(Vex::Zero, r, r, Source::Reg(r)),
        );
        push(format!("push {}", gpr(r, true)), control(Control::Push(r)));
        push(format!("pop {}", gpr(r, true)), control(Control::Pop(r)));
        for value in [0, u32::MAX, 192] {
            push(
                format!("mov {},{value}", gpr(r, false)),
                control(Control::Immediate(r, value)),
            );
        }
        for &source in &sources {
            if matches!(source, Source::Reg(v) if v >= 16) {
                continue;
            }
            for wide in [false, true] {
                let width = if wide { "QWORD" } else { "DWORD" };
                let operand = match source {
                    Source::Reg(v) => gpr(v, wide),
                    _ => memory(source, width),
                };
                for (form, name) in [
                    (Scalar::Load, "{load} mov"),
                    (Scalar::Store, "mov"),
                    (Scalar::Lea, "lea"),
                    (Scalar::Xor, "xor"),
                    (Scalar::Or, "or"),
                    (Scalar::Compare, "cmp"),
                    (Scalar::Bsf, "bsf"),
                ] {
                    if matches!(form, Scalar::Lea) && matches!(source, Source::Reg(_)) {
                        continue;
                    }
                    let assembly = if matches!(
                        form,
                        Scalar::Store | Scalar::Xor | Scalar::Or | Scalar::Compare
                    ) {
                        format!("{name} {operand},{}", gpr(r, wide))
                    } else {
                        format!("{name} {},{operand}", gpr(r, wide))
                    };
                    push(assembly, scalar(form, wide, r, source));
                }
            }
        }
        for base in 0..16 {
            for index in 0..16 {
                if index == 4 {
                    continue;
                }
                // A forced zero disp8 is the encoder's fixed indexed table form.
                let bytes = table_load(r, base, index).unwrap();
                let assembly = format!(
                    "{{disp8}} mov {},DWORD PTR [{}+{}*4+0]",
                    gpr(r, false),
                    gpr(base, true),
                    gpr(index, true)
                );
                push(assembly, Some(bytes));
            }
        }
    }
    push("vzeroupper".into(), control(Control::ZeroUpper));
    push("ret".into(), control(Control::Return));
    for (condition, name) in [
        "jo", "jno", "jb", "jae", "je", "jne", "jbe", "ja", "js", "jns", "jp", "jnp", "jl", "jge",
        "jle", "jg",
    ]
    .into_iter()
    .enumerate()
    {
        push(
            format!("{{disp32}} {name} .+6"),
            control(Control::Branch(Some(condition as u8))),
        );
    }
    push("{disp32} jmp .+5".into(), control(Control::Branch(None)));
    eprintln!("GNU reference: {} forms", cases.len());
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    {
        let mut entry = Bytes::default();
        entry.data[..4].copy_from_slice(&crate::allocate::ENTRY);
        entry.len = 4;
        cases.push(("endbr64".to_owned(), entry));
    }
    reference(&cases);
}

#[test]
fn all_operand_and_patch_failures_preserve_bounds() {
    use Vector::*;
    for (form, a, source, mask, imm) in [
        (Add, 32, Source::Reg(0), None, None),
        (Add, 0, Source::Reg(32), None, None),
        (Add, 0, Source::Rip(0), Some(1), None),
        (Ror, 1, Source::Reg(0), None, Some(0)),
        (Ror, 0, Source::Reg(0), None, None),
        (And, 1, Source::Rip(0), Some(1), None),
        (Store, 0, Source::Reg(0), None, None),
        (Broadcast, 0, Source::Reg(16), None, None),
        (Zero, 0, Source::Reg(1), None, None),
        (Compare, 0, Source::Reg(0), Some(8), None),
    ] {
        assert!(vector(form, 0, a, source, mask, imm).is_none());
    }
    assert!(vector(Compare, 8, 0, Source::Reg(0), None, None).is_none());
    assert!(scalar(Scalar::Load, true, 0, Source::Reg(16)).is_none());
    assert!(scalar(Scalar::Load, true, 16, Source::Reg(0)).is_none());
    assert!(vex(Vex::MaskOr, 0, 0, Source::Reg(8)).is_none());
    assert!(vex(Vex::MaskOr, 0, 8, Source::Reg(0)).is_none());
    assert!(vex(Vex::MaskOr, 8, 0, Source::Reg(0)).is_none());
    assert!(vex(Vex::MaskToGpr, 0, 0, Source::Reg(8)).is_none());
    assert!(vex(Vex::MaskTest, 8, 0, Source::Reg(0)).is_none());
    assert!(vex(Vex::MaskTest, 0, 1, Source::Reg(0)).is_none());
    assert!(vex(Vex::MaskTest, 0, 0, Source::Reg(8)).is_none());
    assert!(vex(Vex::MaskLoad, 8, 0, Source::Base(0, 0)).is_none());
    assert!(vex(Vex::MaskStore, 8, 0, Source::Base(0, 0)).is_none());
    assert!(scalar(Scalar::Lea, true, 0, Source::Reg(0)).is_none());
    assert!(table_load(16, 0, 0).is_none());
    assert!(table_load(0, 16, 0).is_none());
    assert!(table_load(0, 0, 16).is_none());
    assert!(table_load(0, 0, 4).is_none());
    for form in [
        Control::Push(16),
        Control::Pop(16),
        Control::Immediate(16, 0),
        Control::Branch(Some(16)),
    ] {
        assert!(control(form).is_none());
    }
    let mut bytes = [0xa5; 16];
    assert!(relative(&mut bytes, usize::MAX, 16, 0).is_none());
    assert!(relative(&mut bytes, 13, 16, 0).is_none());
    assert!(relative(&mut bytes, 0, 17, 0).is_none());
    assert!(relative(&mut bytes, 0, 4, usize::MAX).is_none());
    assert_eq!(bytes, [0xa5; 16]);
    let mut full = Bytes {
        data: [0; 16],
        len: 16,
        displacement: None,
    };
    assert!(full.put([1]).is_none());
    assert_eq!(full.len, 16);
}

#[test]
fn branch_and_rip_fixups_use_the_complete_instruction_end() {
    let mut cases = Vec::new();
    for displacement in [-1234_i32, -1, 0, 127, 1234] {
        for form in [Control::Branch(None), Control::Branch(Some(4))] {
            let mut bytes = control(form).unwrap();
            let end = bytes.len + 4096;
            let mut image = vec![0; end];
            relative(
                &mut image,
                end - 4,
                end,
                (end as i64 + i64::from(displacement)) as usize,
            )
            .unwrap();
            bytes.data[bytes.len - 4..bytes.len].copy_from_slice(&image[end - 4..end]);
            let name = if matches!(form, Control::Branch(None)) {
                "jmp"
            } else {
                "je"
            };
            cases.push((
                format!(
                    "{{disp32}} {name} .{:+}",
                    bytes.len as i64 + i64::from(displacement)
                ),
                bytes,
            ));
        }
        let mut bytes = vector(Vector::Ternary, 31, 17, Source::Rip(0), None, Some(150)).unwrap();
        let mut image = vec![0; 4096 + bytes.len];
        let end = image.len();
        relative(
            &mut image,
            end - 5,
            end,
            (end as i64 + i64::from(displacement)) as usize,
        )
        .unwrap();
        bytes.data[bytes.len - 5..bytes.len - 1].copy_from_slice(&image[end - 5..end - 1]);
        cases.push((
            format!("vpternlogd zmm31,zmm17,ZMMWORD PTR [rip{displacement:+}],150"),
            bytes,
        ));
    }
    eprintln!("GNU reference: {} forms", cases.len());
    reference(&cases);
}

#[test]
fn scalar_broadcast_forms_match_gnu_with_scale_four_displacements() {
    let mut cases = Vec::new();
    for r in 0..32 {
        for base in [0, 4, 5, 12, 13, 15] {
            for d in [-2147483648, -516, -512, -4, 0, 1, 4, 508, 512, 2147483647] {
                for source in [Source::SplatBase(base, d), Source::SplatRip(d)] {
                    let mem = memory(source, "DWORD");
                    for (form, name) in [
                        (Vector::Add, "vpaddd"),
                        (Vector::Sub, "vpsubd"),
                        (Vector::Xor, "vpxord"),
                        (Vector::And, "vpandd"),
                        (Vector::Ternary, "vpternlogd"),
                    ] {
                        let imm = matches!(form, Vector::Ternary).then_some(150);
                        let text = format!(
                            "{name} zmm{r},zmm{},{}{{1to16}}{}",
                            (r + 17) % 32,
                            mem,
                            if imm.is_some() { ",150" } else { "" }
                        );
                        cases.push((
                            text,
                            vector(form, r, (r + 17) % 32, source, None, imm).unwrap(),
                        ));
                    }
                    let mask = r % 7 + 1;
                    cases.push((
                        format!("vpcmpeqd k{mask}{{k{mask}}},zmm{r},{mem}{{1to16}}"),
                        vector(Vector::Compare, mask, r, source, Some(mask), None).unwrap(),
                    ));
                    let destination = r % 8;
                    cases.push((
                        format!("vpcmpeqd k{destination},zmm{r},{mem}{{1to16}}"),
                        vector(Vector::Compare, destination, r, source, None, None).unwrap(),
                    ));
                    cases.push((
                        format!("vpbroadcastd zmm{r},{mem}"),
                        vector(Vector::Splat, r, 0, source, None, None).unwrap(),
                    ));
                }
            }
        }
    }
    reference(&cases);
    assert_eq!(
        vector(Vector::Add, 0, 0, Source::SplatBase(3, 508), None, None)
            .unwrap()
            .len,
        7
    );
    assert_eq!(
        vector(Vector::Add, 0, 0, Source::SplatBase(3, 512), None, None)
            .unwrap()
            .len,
        10
    );
    for form in [
        Vector::Load,
        Vector::Store,
        Vector::Ror,
        Vector::Shr,
        Vector::Shl,
        Vector::Broadcast,
        Vector::Zero,
    ] {
        let imm = matches!(form, Vector::Ror | Vector::Shr | Vector::Shl).then_some(7);
        assert!(vector(form, 0, 0, Source::SplatBase(0, 0), None, imm).is_none());
    }
    assert!(vector(Vector::Splat, 0, 0, Source::Reg(0), None, None).is_none());
    assert!(scalar(Scalar::Load, false, 0, Source::SplatRip(0)).is_none());
    assert!(vex(Vex::MaskLoad, 0, 0, Source::SplatRip(0)).is_none());
}
