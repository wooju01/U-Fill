use ufill::repositories::drugs::nfkc_fold;

/// Python NFKC 출력과 대조한다 (케이스는 venv Python으로 뽑아 고정).
#[test]
fn nfkc_matches_python() {
    let cases = [
        ("\u{2460}\u{2461}\u{2462}", "123"),
        ("(\u{C8FC})", "(\u{C8FC})"),
        ("\u{FB01}le", "file"),
        ("\u{2167}", "VIII"),
        ("\u{BD}", "1\u{2044}2"),
        ("\u{338E}", "mg"),
        ("\u{FF21}\u{FF22}\u{FF23}\u{FF11}\u{FF12}\u{FF13}", "ABC123"),
        ("\u{3000}", " "),
        ("\u{314F}\u{3151}", "\u{1161}\u{1163}"),
        ("\u{FF71}\u{FF72}", "\u{30A2}\u{30A4}"),
        ("\u{AC00}\u{B098}\u{B2E4}", "\u{AC00}\u{B098}\u{B2E4}"),
        ("plain", "plain"),
        (
            "\u{D0C0}\u{C774}\u{B808}\u{B180}\u{FF15}\u{FF10}\u{FF10}\u{338E}",
            "\u{D0C0}\u{C774}\u{B808}\u{B180}500mg",
        ),
        ("\u{FF21}(\u{C8FC})\u{2460}", "A(\u{C8FC})1"),
        ("\u{33C8}", "dB"),
    ];
    for (input, want) in cases {
        assert_eq!(nfkc_fold(input), want, "입력 {input:?}");
    }
}
