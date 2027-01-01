use pdf_agent_core::{
    config::PipelineConfig,
    context::{PipelineContext, ServiceRegistry},
    processors::{
        equation_processor::EquationProcessor, table_processor::TableProcessor,
        traits::DocumentProcessor,
    },
    renderers::{markdown_renderer::MarkdownRenderer, traits::DocumentRenderer},
    schema::{
        bbox::BBox, block::Block, block_type::BlockType, document::Document, line::Line,
        page::Page, span::Span,
    },
};

fn line(y: f64, items: &[(&str, f64, f64, f64, f64)]) -> Line {
    let spans: Vec<_> = items
        .iter()
        .map(|&(text, x, width, offset, h)| {
            Span::new(
                text.into(),
                "Native".into(),
                h,
                BBox::new(x, y + offset, x + width, y + offset + h),
                vec![],
            )
        })
        .collect();
    let bbox = spans
        .iter()
        .map(|s| s.bbox)
        .reduce(|a, b| a.merge(&b))
        .unwrap();
    Line::new(spans, bbox)
}

fn markdown(kind: BlockType, lines: Vec<Line>) -> String {
    let raw = lines.iter().map(Line::text).collect::<Vec<_>>().join("\n");
    let block = Block::new(
        "sample".into(),
        BBox::new(0., 0., 300., 300.),
        kind,
        raw,
        lines,
    );
    let mut doc = Document::new(
        "geometry.pdf".into(),
        vec![Page::new(0, 600., 800., vec![block])],
    );
    let ctx = PipelineContext::new(PipelineConfig::default(), ServiceRegistry::new());
    TableProcessor.process(&mut doc, &ctx).unwrap();
    EquationProcessor.process(&mut doc, &ctx).unwrap();
    MarkdownRenderer.render(&doc, &ctx).unwrap()
}

#[test]
fn stacked_radical_fraction_preserves_scripts_and_surrounding_terms() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("AB", 40., 14., 0., 10.), ("T", 54., 5., -2., 6.)]),
            line(
                17.,
                &[("f = (√", 5., 44., 0., 17.), (")Z", 61., 11., 0., 10.)],
            ),
            line(25., &[("n", 49., 6., 0., 10.), ("i", 55., 3., 4., 6.)]),
        ],
    );
    assert!(md.contains(r"f = (\frac{AB^{T}}{\sqrt{n_{i}}})Z"), "{md}");
}

#[test]
fn ordinary_fraction_with_detached_punctuation_and_subscript() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("xy", 44., 12., 0., 10.)]),
            line(
                17.,
                &[
                    (r"\alpha", 8., 8., 0., 10.),
                    ("j", 16., 4., 5., 6.),
                    ("=", 24., 8., 0., 10.),
                ],
            ),
            line(17., &[(".", 66., 3., 0., 10.)]),
            line(24., &[("1 - xy", 36., 28., 0., 10.)]),
        ],
    );
    assert!(md.contains(r"\alpha_{j} =\frac{xy}{1 - xy}."), "{md}");
}

#[test]
fn unrelated_multiline_math_is_preserved_for_review() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("a = b", 10., 30., 0., 10.)]),
            line(25., &[("x =", 10., 20., 0., 10.), ("y", 45., 10., 0., 10.)]),
            line(40., &[("z", 10., 10., 0., 10.)]),
        ],
    );
    assert!(md.contains("a = b\nx = y\nz"));
    assert!(!md.contains(r"\frac"));
    assert!(md.contains("Review page 1"));
}

#[test]
fn wide_cell_does_not_collapse_columns_or_shift_empty_cells() {
    let md = markdown(
        BlockType::Table,
        vec![
            line(
                10.,
                &[
                    ("A", 10., 12., 0., 10.),
                    ("B", 40., 12., 0., 10.),
                    ("C", 70., 12., 0., 10.),
                ],
            ),
            line(
                25.,
                &[
                    ("1", 10., 12., 0., 10.),
                    ("2", 40., 12., 0., 10.),
                    ("3", 70., 12., 0., 10.),
                ],
            ),
            line(
                40.,
                &[
                    ("wide label", 10., 48., 0., 10.),
                    ("x|y", 70., 12., 0., 10.),
                ],
            ),
            line(55., &[("4", 10., 12., 0., 10.), ("6", 70., 12., 0., 10.)]),
        ],
    );
    assert!(md.contains("| A | B | C |"), "{md}");
    assert!(md.contains("| 1 | 2 | 3 |"));
    assert!(md.contains(r"| wide label |  | x\|y |"));
    assert!(md.contains("| 4 |  | 6 |"));
}

#[test]
fn stacked_headers_are_read_top_down_and_do_not_set_column_count() {
    let md = markdown(
        BlockType::Table,
        vec![
            line(10., &[("train", 71., 10., 0., 10.)]),
            line(15., &[("D", 10., 12., 0., 10.), ("H", 40., 12., 0., 10.)]),
            line(18., &[("steps", 70., 12., 0., 10.)]),
            line(
                30.,
                &[
                    ("12", 10., 12., 0., 10.),
                    ("8", 40., 12., 0., 10.),
                    ("10K", 70., 12., 0., 10.),
                ],
            ),
            line(
                45.,
                &[
                    ("wide label", 10., 48., 0., 10.),
                    ("20K", 70., 12., 0., 10.),
                ],
            ),
        ],
    );
    assert!(md.contains("| D | H | train steps |"), "{md}");
    assert!(md.contains("| 12 | 8 | 10K |"));
}

#[test]
fn single_running_header_is_not_a_table() {
    let md = markdown(
        BlockType::Table,
        vec![line(
            10.,
            &[
                ("Journal", 10., 50., 0., 10.),
                ("Vol 5", 120., 25., 0., 10.),
            ],
        )],
    );
    assert!(!md.contains("| ---"), "{md}");
    assert!(md.contains("Journal Vol 5"));
}

#[test]
fn native_math_reconstructs_norms_and_negative_exponents() {
    let md = markdown(
        BlockType::Equation,
        vec![line(
            10.,
            &[
                (r"\kappa", 10., 7., 0., 10.),
                (r"\infty", 17., 7., 4., 7.),
                (r"(A) = \| A", 25., 38., 0., 10.),
                ("- 1", 63., 9., -2., 7.),
                (r"\|", 73., 5., 0., 10.),
                (r"\infty", 78., 7., 4., 7.),
            ],
        )],
    );
    assert!(
        md.contains(r"\kappa_{\infty} (A) = \| A^{-1} \|_{\infty}"),
        "{md}"
    );
}

#[test]
fn overlapping_visual_lines_recover_hat_and_compound_indices() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(
                10.,
                &[
                    ("(1)", 2., 10., 0., 10.),
                    (",", 90., 3., 0., 10.),
                    ("u", 96., 6., 0., 10.),
                    ("s", 102., 4., 4., 6.),
                ],
            ),
            line(
                10.,
                &[
                    (r"x\widehat", 30., 10., 0., 14.),
                    ("i+1", 40., 12., 4., 6.),
                    ("= z", 60., 16., 0., 10.),
                ],
            ),
        ],
    );
    assert!(md.contains(r"(1) \widehat{x}_{i+1} = z , u_{s}"), "{md}");
}

#[test]
fn an_accent_binds_only_to_the_last_glyph_of_a_product() {
    let md = markdown(
        BlockType::Equation,
        vec![line(
            12.,
            &[
                (r"b - Ax\widehat", 10., 35., 0., 14.),
                ("i", 45., 5., 4., 6.),
                ("= r", 55., 20., 0., 10.),
            ],
        )],
    );
    assert!(md.contains(r"b - A\widehat{x}_{i} = r"), "{md}");
}

#[test]
fn dual_limits_and_distant_equation_number() {
    let md = markdown(
        BlockType::Equation,
        vec![line(
            10.,
            &[
                ("y =", 1., 18., 0., 10.),
                ("∑", 21., 11., 0., 10.),
                ("i=1", 32., 8., 5., 7.),
                ("n", 32., 4., -3., 7.),
                ("a", 43., 6., 0., 10.),
                ("i", 49., 4., 4., 7.),
                ("(7)", 110., 14., -3., 7.),
            ],
        )],
    );
    assert!(md.contains(r"y = \sum_{i=1}^{n} a_{i} (7)"), "{md}");
}

#[test]
fn preserve_explicit_latex_and_avoid_mistaking_small_prose_for_indices() {
    let md = markdown(
        BlockType::Equation,
        vec![line(
            10.,
            &[
                (r"\frac{a_{b}}{c} = d", 1., 45., 0., 10.),
                ("note", 46., 18., 4., 6.),
            ],
        )],
    );
    assert!(md.contains(r"\frac{a_{b}}{c} = d note"), "{md}");
}

#[test]
fn aligned_derivation_preserves_steps_indices_and_detached_number() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(
                10.,
                &[
                    ("u", 30., 8., 0., 10.),
                    ("k", 38., 5., 4., 6.),
                    ("= a", 50., 20., 0., 10.),
                ],
            ),
            line(
                26.,
                &[("(4.2)", 1., 18., 0., 10.), (".", 101., 3., 0., 10.)],
            ),
            line(
                26.,
                &[(r"\leq b", 50., 23., 0., 10.), ("-1", 73., 6., -3., 6.)],
            ),
            line(42., &[("+ c", 58., 20., 0., 10.)]),
        ],
    );
    assert!(md.contains(r"\begin{aligned}"), "{md}");
    assert!(md.contains(r"u_{k} &= a \\"));
    assert!(md.contains(r"&\leq b^{-1} . \quad (4.2) \\"));
    assert!(md.contains(r"&\quad + c"));
    assert!(md.contains(r"\end{aligned}"));
}

#[test]
fn fractions_in_long_derivations_keep_both_factors() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("p = q", 5., 28., 0., 10.)]),
            line(26., &[("x", 55., 7., 0., 10.), ("i", 62., 4., 4., 6.)]),
            line(33., &[(r"\leq a", 20., 20., 0., 10.)]),
            line(33., &[("b", 80., 9., 0., 10.)]),
            line(40., &[("1 - z", 45., 30., 0., 10.)]),
            line(56., &[("+ r", 30., 20., 0., 10.)]),
        ],
    );
    assert!(md.contains(r"&\leq a \frac{x_{i}}{1 - z} b"), "{md}");
    assert!(md.contains(r"&\quad + r"));
}

#[test]
fn preserve_separate_expressions_without_continuation() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("u = a", 10., 35., 0., 10.)]),
            line(30., &[("v = b", 150., 35., 0., 10.)]),
        ],
    );
    assert!(!md.contains(r"\begin{aligned}"));
    assert!(md.contains("u = a\nv = b"));
}

#[test]
fn paired_superscript_and_subscript_in_one_pdf_span() {
    use pdf_agent_core::schema::Char;
    let mut formula = line(
        10.,
        &[
            (r"z = \gamma", 10., 42., 0., 10.),
            ("rp", 52., 5., -2., 13.),
        ],
    );
    formula.spans[1].font_size = 7.;
    formula.spans[1].chars = vec![
        Char::new("r".into(), BBox::new(52., 8., 57., 14.)),
        Char::new("p".into(), BBox::new(52., 15., 57., 21.)),
    ];
    let md = markdown(BlockType::Equation, vec![formula.clone()]);
    assert!(md.contains(r"\gamma^{r}_{p}"), "{md}");
    formula.spans[1].chars[1].bbox.x0 = 57.;
    let distinct = markdown(BlockType::Equation, vec![formula]);
    assert!(!distinct.contains("^{r}_{p}"));
}

#[test]
fn fraction_can_be_the_left_hand_side_of_a_bound() {
    let md = markdown(
        BlockType::Equation,
        vec![
            line(10., &[("x + y", 20., 24., 0., 10.)]),
            line(17., &[(r"\lesssim a", 48., 40., 0., 10.)]),
            line(24., &[("z", 28., 8., 0., 10.)]),
        ],
    );
    assert!(md.contains(r"\frac{x + y}{z} \lesssim a"), "{md}");
}

#[test]
fn separate_definitions_with_stacked_fractions() {
    let mut lines = Vec::new();
    for (y, name) in [(10., "a = ("), (40., "b = (")] {
        lines.extend([
            line(y, &[(name, 10., 29., 0., 24.)]),
            line(y, &[("n", 46., 8., 0., 10.)]),
            line(y, &[(")", 62., 8., 0., 24.)]),
            line(y + 14., &[("1 - x", 40., 20., 0., 10.)]),
        ]);
    }
    let md = markdown(BlockType::Equation, lines);
    assert!(md.contains(r"a &= ( \frac{n}{1 - x} ) \\"), "{md}");
    assert!(md.contains(r"b &= ( \frac{n}{1 - x} )"));
}

#[test]
fn existing_aligned_latex_is_not_rewritten() {
    let raw = r"\begin{aligned}x &= a \\ &= b\end{aligned}";
    let md = markdown(
        BlockType::Equation,
        vec![line(10., &[(raw, 10., 50., 0., 10.)])],
    );
    assert!(md.contains(raw));
}
