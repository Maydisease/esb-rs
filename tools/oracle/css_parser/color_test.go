package css_parser

import (
	"bufio"
	"fmt"
	goast "go/ast"
	goparser "go/parser"
	gotoken "go/token"
	"hash/fnv"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/css_lexer"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

// The declaration passes are developed independently. Run alongside TestZZOracle
// but write a separate corpus so the core parser fixture remains unchanged.
// Run tools/oracle/css_parser/color_transcript.sh N for the full transcript of line N.
func TestMain(m *testing.M) {
	if code := m.Run(); code != 0 {
		os.Exit(code)
	}
	path := os.Getenv("ORACLE_OUT")
	if filepath.Base(path) != "css_parser.tsv.tmp" {
		return
	}
	f, err := os.Create(filepath.Join(filepath.Dir(path), "color.tsv"))
	if err != nil {
		panic(err)
	}
	w := bufio.NewWriter(f)
	transcript, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	line, samples := 0, 0
	emit := func(key, result string) {
		line++
		if line == transcript {
			if out := os.Getenv("ORACLE_TRANSCRIPT_OUT"); out != "" {
				if err := os.WriteFile(out, []byte(key+"\n"+result+"\n"), 0600); err != nil {
					panic(err)
				}
			}
		}
		// Leave a small set of short transcripts directly readable in the fixture.
		if samples < 128 && strings.HasPrefix(key, "r\t") && len(result) <= 240 {
			fmt.Fprintf(w, "%s\t=%s\n", key, strings.TrimSuffix(result, " "))
			samples++
			return
		}
		hash := fnv.New64a()
		hash.Write([]byte(result))
		fmt.Fprintf(w, "%s\t%016x\n", key, hash.Sum64())
	}
	colorSpaceCases(emit)
	colorMathCases(emit)
	colorTokenCases(emit)
	if err := w.Flush(); err != nil {
		panic(err)
	}
	if err := f.Close(); err != nil {
		panic(err)
	}
}

func colorBits(v F64) uint64 { return math.Float64bits(v.Value()) }

func colorSpaceCases(emit func(string, string)) {
	check := func(a, b, c float64) {
		x, y, z := helpers.NewF64(a), helpers.NewF64(b), helpers.NewF64(c)
		var s strings.Builder
		push := func(r, g, b F64) { fmt.Fprintf(&s, "%016x%016x%016x ", colorBits(r), colorBits(g), colorBits(b)) }
		for _, f := range []func(F64, F64, F64) (F64, F64, F64){
			lin_srgb, gam_srgb, lin_srgb_to_xyz, xyz_to_lin_srgb,
			lin_p3, gam_p3, lin_p3_to_xyz, xyz_to_lin_p3,
			lin_prophoto, gam_prophoto, lin_prophoto_to_xyz, xyz_to_lin_prophoto,
			lin_a98rgb, gam_a98rgb, lin_a98rgb_to_xyz, xyz_to_lin_a98rgb,
			lin_2020, gam_2020, lin_2020_to_xyz, xyz_to_lin_2020, d65_to_d50, d50_to_d65,
			xyz_to_lab, lab_to_xyz, lab_to_lch, lch_to_lab, xyz_to_oklab, oklab_to_xyz, oklab_to_oklch, oklch_to_oklab, gamut_mapping_xyz_to_srgb, rgb_to_hsl, rgb_to_hwb,
		} {
			push(f(x, y, z))
		}
		for space := colorSpace_a98_rgb; space <= colorSpace_xyz_d65; space++ {
			push(xyz_to_colorSpace(x, y, z, space))
			push(colorSpace_to_xyz(x, y, z, space))
		}
		emit(fmt.Sprintf("space\t%x\t%x\t%x", colorBits(x), colorBits(y), colorBits(z)), s.String())
	}
	for _, n := range []float64{
		0, 216.0 / 24389, d50_x * 216 / 24389, d50_z * 216 / 24389, 8, 0.0001, 0.02, 0.5, 0.0031308, 0.04045,
		15.0 / 512, 15.5 / 512, 16.0 / 512, 16.5 / 512, 17.0 / 512, 1.0 / 512, 0.018053968510807, 0.018053968510807 * 4.5, 1, 255,
	} {
		check(math.Nextafter(n, math.Inf(-1)), n, math.Nextafter(n, math.Inf(1)))
		check(-n, n, -n)
	}
	for _, n := range []float64{math.Nextafter(8, 0), 8, math.Nextafter(8, 9)} {
		check(n, 0, 0)
	}
	for _, n := range []float64{216.0 / 24389, d50_x * 216 / 24389, d50_z * 216 / 24389} {
		for _, v := range []float64{math.Nextafter(n, 0), n, math.Nextafter(n, 1)} {
			check(v, v, v)
		}
	}
	for _, n := range []float64{-1, 0, 1, 49, 50, 51, 99, 100, 101, 359, 360, 361} {
		check(n, 50, n)
		check(n, n, n)
	}
	// These XYZ triples give exactly L=0 and exactly delta E=0.02 on the
	// first chroma bisection, respectively. Probe both sides as well.
	for _, p := range [][3]float64{
		{4.92447690732009252e-2, 1e-3, -0.1},
		{6.14789768456381446e-6, -2.80032360499966635e-7, -4.17799866258059744e-7},
	} {
		for _, scale := range []float64{1 - 1e-12, 1, 1 + 1e-12} {
			check(p[0]*scale, p[1], p[2])
		}
	}
	check(0, math.Copysign(0, -1), 100)
	// Very dark, slightly out-of-gamut colors exercise the chroma search
	// stopping condition before a candidate can pass the JND check.
	for _, l := range []float64{0, 0.00001, 0.00005, 0.99999, 1, 1.00001} {
		for _, c := range []float64{0, 0.00009999, 0.0001, 0.00010001, 0.0002, 0.0005, 0.01999, 0.02, 0.02001} {
			x, y, z := oklab_to_xyz(helpers.NewF64(l), helpers.NewF64(c), helpers.NewF64(0))
			check(x.Value(), y.Value(), z.Value())
		}
	}
	for i := 1; i <= 512; i++ {
		check(float64(i-152)/237, float64(i%73)/51, float64(i%37-20)/17)
	}
}

// The low bits are the Go feature flags. The high three bits select syntax
// minification, whitespace minification and the wouldClipColor probe.
const (
	colorSyntax      uint16 = 1 << 13
	colorWhitespace  uint16 = 1 << 14
	colorProbe       uint16 = 1 << 15
	colorOptions            = colorSyntax | colorWhitespace | colorProbe
	colorFeatures           = compat.ColorFunctions | compat.HWB | compat.HexRGBA | compat.Modern_RGB_HSL | compat.RebeccaPurple
	gradientFeatures        = compat.GradientInterpolation | compat.GradientMidpoints | compat.GradientDoublePosition
)

// Run the actual lexer and declaration value converter. Keep calc() intact
// while tokenizing these inputs so this suite is independent of css_reduce_calc.
// Both modes of the color and gradient passes still run on those same tokens.
func colorTranscript(input string, flags uint16, gradient bool) string {
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	source := test.SourceForTest(input)
	res := css_lexer.Tokenize(log, source, css_lexer.Options{})
	p := parser{log: log, source: source, tokens: res.Tokens, tracker: logger.MakeLineColumnTracker(&source), prevError: logger.Loc{Start: -1}}
	p.options.minifyWhitespace = flags&colorWhitespace != 0
	p.options.minifySyntax = flags&colorSyntax != 0 && !strings.Contains(input, "calc(")
	p.options.unsupportedCSSFeatures = compat.CSSFeature(flags &^ colorOptions)
	tokens := p.convertTokens(res.Tokens)
	p.options.minifySyntax = flags&colorSyntax != 0
	var s serializer
	s.unum(uint64(flags))
	var clipped bool
	var probe *bool
	if flags&colorProbe != 0 {
		probe = &clipped
	}
	for _, token := range tokens {
		if gradient {
			token = p.lowerAndMinifyGradient(token, probe)
		} else {
			s.flag(looksLikeColor(token))
			color, ok := parseColor(token)
			s.flag(ok)
			if ok {
				s.unum(uint64(color.hex))
				s.flag(color.hasColorSpace)
				s.unum(colorBits(color.x))
				s.unum(colorBits(color.y))
				s.unum(colorBits(color.z))
			}
			angle, ok := degreesForAngle(token)
			s.flag(ok)
			if ok {
				s.unum(math.Float64bits(angle))
			}
			token = p.lowerAndMinifyColor(token, probe)
		}
		s.token(token)
	}
	s.flag(clipped)
	s.str(serializeLogs(log.Done()))
	return s.b.String()
}

// Exercise every subset of flags relevant to this value, including minifying
// syntax and whitespace independently and with or without a clipping probe.
func colorMatrix(emit func(string, string), input string, features compat.CSSFeature, gradient bool) {
	mask := uint16(features) | colorOptions
	var s strings.Builder
	for flags := mask; ; flags = (flags - 1) & mask {
		s.WriteString(colorTranscript(input, flags, gradient))
		if flags == 0 {
			break
		}
	}
	kind := "color"
	if gradient {
		kind = "gradient"
	}
	emit(fmt.Sprintf("%s\t%x\t%x", kind, mask, input), s.String())
}

var colorProfiles = []string{"a98-rgb", "display-p3", "prophoto-rgb", "rec2020", "srgb", "srgb-linear", "xyz", "xyz-d50", "xyz-d65"}
var gradientNames = []string{"linear-gradient", "radial-gradient", "conic-gradient", "repeating-linear-gradient", "repeating-radial-gradient", "repeating-conic-gradient"}

// Extract the inputs of the upstream color tests, including every occurrence
// of the "gradient" loop variable and the concatenations assigned to "code".
func upstreamColors(add func(string), gradient func(string)) {
	file, err := goparser.ParseFile(gotoken.NewFileSet(), "css_parser_test.go", nil, 0)
	if err != nil {
		panic(err)
	}
	for _, decl := range file.Decls {
		fn, ok := decl.(*goast.FuncDecl)
		if !ok {
			continue
		}
		names := []string{""}
		switch fn.Name.Name {
		case "TestHexColor", "TestColorFunctions", "TestColorNames", "TestColorRGBA", "TestColorHSLA", "TestLowerColor":
		case "TestGradient":
			names = gradientNames
		default:
			continue
		}
		for _, name := range names {
			var code string
			var eval func(goast.Expr) string
			eval = func(e goast.Expr) string {
				if s, ok := evalStringExpr(e); ok {
					return s
				}
				switch x := e.(type) {
				case *goast.BinaryExpr:
					if x.Op == gotoken.ADD {
						return eval(x.X) + eval(x.Y)
					}
				case *goast.Ident:
					switch x.Name {
					case "gradient":
						return name
					case "code":
						return code
					}
				}
				panic(fmt.Sprintf("unknown color test expression %v", e))
			}
			goast.Inspect(fn.Body, func(node goast.Node) bool {
				switch x := node.(type) {
				case *goast.AssignStmt:
					if ident, ok := x.Lhs[0].(*goast.Ident); ok && ident.Name == "code" {
						code = eval(x.Rhs[0])
					}
				case *goast.CallExpr:
					if ident, ok := x.Fun.(*goast.Ident); ok && strings.HasPrefix(ident.Name, "expectPrinted") {
						i := 1
						if ident.Name == "expectPrintedLowerUnsupported" {
							i++
						}
						input := eval(x.Args[i])
						_, body, ok := strings.Cut(input, "{")
						if !ok {
							panic(input)
						}
						for _, decl := range strings.Split(strings.TrimSuffix(body, "}"), ";") {
							prop, value, ok := strings.Cut(decl, ":")
							if !ok || strings.TrimSpace(prop) == "before" || strings.TrimSpace(prop) == "after" {
								continue
							}
							if name == "" {
								add(strings.TrimSpace(value))
							} else {
								gradient(strings.TrimSpace(value))
							}
						}
					}
				}
				return true
			})
		}
	}
}

func colorTokenCases(emit func(string, string)) {
	seen := map[string]bool{}
	add := func(input string) {
		if seen[input] {
			return
		}
		seen[input] = true
		var features compat.CSSFeature
		lower := strings.ToLower(input)
		if strings.Contains(input, "#") {
			features |= compat.HexRGBA
		}
		if strings.Contains(lower, "rebeccapurple") {
			features |= compat.RebeccaPurple
		}
		if strings.Contains(lower, "rgb") || strings.Contains(lower, "hsl") {
			features |= compat.Modern_RGB_HSL | compat.HexRGBA
		}
		if strings.Contains(lower, "hwb") {
			features |= compat.HWB | compat.HexRGBA
		}
		if strings.Contains(lower, "color(") || strings.Contains(lower, "lab(") || strings.Contains(lower, "lch(") {
			features |= compat.ColorFunctions | compat.HexRGBA
		}
		colorMatrix(emit, input, features, false)
	}
	gradients := []string{}
	upstreamColors(add, func(input string) { gradients = append(gradients, input) })
	colorMatrix(emit, "Rebeccapurple #fedc rgba(1 2 3 / 55%) hwb(120 33% 60%) color(display-p3 1 0 0)", colorFeatures, false)
	var names []string
	for name := range colorNameToHex {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		add(name)
		add(strings.ToUpper(name))
		add(fmt.Sprintf("#%08x", colorNameToHex[name]))
	}
	for i := 0; i <= 255; i++ {
		add(fmt.Sprintf("#113355%02x", i))
	}
	for _, input := range []string{
		"", " ", "currentColor", "transparent", "none", "not-a-color", "\xffred", "#\xff00", "rgb(\x80 1 2)",
		"\"unterminated", "/*", "rgb(1 2 3", "rgb(1\n 2 3)", "1e308", "1e309", "-1e309", "hsl(1e308turn 10% 50%)",
		"rgb(1e308 -1e308 1e309)", "rgb(1e-400 1e-309 1e30)", "color-mix(in oklab,red 20%,blue)",
		"color-mix(in hsl longer hue,red,blue)", "var(--x)", "rgb(from #123 r g b / alpha)", "hsl(from red h s l)",
		"color(from red srgb r g b)", "light-dark(white,black)", "hsl(0 0% 0% / none)", "rgba(1, var(--g), 2, .3)",
		"rgb(1 2 3 / 1e309%)", "hwb(30 0% 0% / var(--a))", "color(garbage 1 1 1)", "color(1 2 3 4)",
		"color(display-p3 0 0 0 0 .5)", "hsl(0DEG 20% 20%)", "HSLA(2.2rad 1% 2% / 3%)",
	} {
		add(input)
	}
	for n := 0; n <= 10; n++ {
		for _, digit := range []string{"0", "f", "F", "G", "a", "9"} {
			add("#" + strings.Repeat(digit, n))
		}
	}
	for _, digit := range []string{"/", "0", "1", "8", "9", ":", "@", "A", "B", "E", "F", "G", "`", "a", "b", "e", "f", "g"} {
		add("#01" + digit + "f")
	}
	for _, fn := range []string{"rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "color"} {
		for n := 0; n <= 9; n++ {
			add(fn + "(" + strings.TrimSpace(strings.Repeat("1 ", n)) + ")")
		}
		for _, args := range []string{
			"1 2 3 / 4", "1, 2, 3", "1, 2, 3, 4", "1,2,3 / 4", "1 2 3 / 0%", "1 2 3 / 100%", "1 2% 3% / 50%",
			"none none none", "var(--x) 2% 3%", "1 var(--x) 3%", "1 2% var(--x)", "1 2% 3% / var(--x)", "0 0 0/.5",
			"50% -120% 300% / -1", "1e309 0 0", "from red x y z", "1deg,2%,3%,4%", "calc(1 + 2) 0 0",
			"1.25 -3.5 55.5% / 0.50001",
		} {
			add(fn + "(" + args + ")")
		}
	}
	for _, profile := range append(colorProfiles, "unknown", "--custom", "SRGB") {
		for _, args := range []string{
			"0 0 0", "1 1 1", "-1 2 3 / .5", "0.75 1 0 / 0", "25% 50% 75% / 25%", "none 1 1", "1 none 1", "1 1 none",
			"1 1 1 / none", "150% -20% 123% / 110%",
		} {
			add("color(" + profile + " " + args + ")")
		}
	}
	for _, unit := range []string{"", "deg", "grad", "rad", "turn", "degS", "px", "%"} {
		for _, value := range []string{
			"-360", "-1", "-0", "0", ".5", "1", "59.999", "60", "60.001", "179.999", "180", "180.001", "239.999", "240",
			"240.001", "359", "360", "361", "1e309",
		} {
			add(value + unit)
			add("hsl(" + value + unit + " 66% 50% / 75%)")
		}
	}
	for _, value := range []string{
		"-1", "-.5", "0", ".499", ".5", ".501", "1", "49.999", "50", "50.001", "99", "100", "101", "254", "254.499",
		"254.5", "255", "255.5", "256",
	} {
		add("rgb(" + value + " 0 255 / " + value + ")")
		add("hwb(210 50% " + value + "%)")
		add("hsl(210 75% " + value + "%)")
	}
	for _, input := range []string{
		"rgb(1e308 -1e308 0)", "rgb(1e308% 0% 0%)", "rgb(-1e308% 0% 0%)",
		"color(xyz 1e100 1e100 1e100)", "hsl(-1e308turn 10% 40%)", "hsl(1e309deg 10% 40%)",
		"hsl(1e309 10% 40%)", "hsl(1e-30 50% 50%)", "rgb(254.5 -0.5 .5 / 50%)",
		"rgb( -1 0 1 / -1%)", "rgb(254 255 256/101%)", "rgb(0%,1%,2%,1e309%)",
		"r\\67 b(10 20 30 / 0.5)", "#ff\\66", "ＣＯＬＯＲ(1 2 3)", "rEd/*", "hsl(5.625deg 25% 50%)",
		"color(from var(--fg) display-p3 r g b)", "lab(from white l a b)", "lch(from black l c h)", "oklab(from gray l a b / alpha)",
		"oklch(from red l c h)", "hwb(from black h w b)", "colOr-Mix(in lch longer hue, #fed, #abc)",
	} {
		add(input)
	}
	clippingCases(add)
	randomColorCases(emit)
	gradientCases(emit, gradients)
}

func randomColorCases(emit func(string, string)) {
	rng := rand.New(rand.NewSource(0xC055))
	for i := 0; i < 24576; i++ {
		a, b, c, d := rng.Intn(400)-50, rng.Intn(400)-80, rng.Intn(400)-90, rng.Intn(130)-15
		var input string
		switch i % 12 {
		case 0:
			input = fmt.Sprintf("#%08x", rng.Uint32())
		case 1:
			input = fmt.Sprintf("rgb(%d %d %d/%d%%)", a, b, c, d)
		case 2:
			input = fmt.Sprintf("rgba(%d%%,%d%%,%d%%,%d%%)", a, b, c, d)
		case 3, 4:
			unit := []string{"", "deg", "turn", "rad", "grad"}[rng.Intn(5)]
			fn := "hsl"
			if i%12 == 4 {
				fn = "hwb"
			}
			input = fmt.Sprintf("%s(%d%s %d%% %d%%/%d%%)", fn, 3*a, unit, b/2, c/2, d)
		case 5, 6, 7, 8:
			fn := []string{"lab", "lch", "oklab", "oklch"}[i%12-5]
			unit := "%"
			if i%2 == 0 {
				unit = "deg"
			}
			input = fmt.Sprintf("%s(%d%% %d%% %d%s/%d%%)", fn, a/3, b-50, c, unit, d)
		default:
			input = fmt.Sprintf("color(%s %d%% %d%% %d%%/%d%%)", colorProfiles[rng.Intn(len(colorProfiles))], a/3, b/3, c/3, d)
		}
		flags := uint16(rng.Uint32())&(uint16(colorFeatures)|colorOptions) | colorSyntax
		emit(fmt.Sprintf("r\t%x\t%s", flags, input), colorTranscript(input, flags, false))
	}
}

// The inverse matrix and transfer curve land exactly at -0.5/255 or
// 255.5/255 for each successive sRGB channel, plus neighbors on either side.
func clippingCases(add func(string)) {
	for _, p := range [][3]float64{
		{-6.25858676722454112e-5, -3.22708380185015442e-5, -2.93371254713650386e-6},
		{4.14232683627374754e-1, 2.13588727495365116e-1, 1.94171570450331933e-2},
		{-5.42682479487460986e-5, -1.08536495897492251e-4, -1.80894159829153764e-5},
		{3.59181438552362009e-1, 7.18362877104724240e-1, 1.19727146184120711e-1},
		{-2.73903946460622220e-5, -1.09561578584249552e-5, -1.44256078469261927e-4},
		{1.81286879959367514e-1, 7.25147519837475579e-2, 9.54777567786009640e-1},
	} {
		for _, scale := range []float64{1 - 1e-12, 1, 1 + 1e-12} {
			add(fmt.Sprintf("color(xyz %.17g %.17g %.17g)", p[0]*scale, p[1]*scale, p[2]*scale))
		}
	}
}

func gradientCases(emit func(string, string), upstream []string) {
	seen := map[string]bool{}
	add := func(input string, features compat.CSSFeature) {
		if seen[input] {
			return
		}
		seen[input] = true
		colorMatrix(emit, input, features, true)
	}
	// A hint at zero selects the right endpoint. Its distance from the
	// sRGB midpoint is exactly (4/255)^2 for the middle XYZ value.
	for _, scale := range []float64{1 - 1e-12, 1, 1 + 1e-12} {
		add(fmt.Sprintf("linear-gradient(in xyz,black,0%%,color(xyz %.17g 1e-6 0))", 7.18310924973079249e-4*scale), gradientFeatures|compat.ColorFunctions)
	}
	// A single position must retain its original whitespace. A zero must
	// survive interpolation if it is the only position term.
	add("linear-gradient(rgb(1 2 3)calc(1px),blue)", gradientFeatures)
	add("linear-gradient(in lab,red -10px,blue 10px)", gradientFeatures)
	add("linear-gradient(in lab,red 0%,blue 0%)", gradientFeatures)
	// Exercise all eight flags together, including flags that only apply to
	// individual color stops, in a single gradient.
	add("linear-gradient(in oklab,rebeccapurple 0% 5%,20%,#abcd,rgb(0 0 0 / 30%),hwb(60 0% 0%),color(display-p3 1 0 0))", colorFeatures|gradientFeatures)
	// In the reference the expansion scan indexes past the last stop for
	// this malformed input. Capture its original, unexpanded token sequence.
	for _, name := range gradientNames {
		input := name + "(red,25%,)"
		func() {
			defer func() {
				if r := recover(); r == nil || !strings.Contains(fmt.Sprint(r), "index out of range") {
					panic(fmt.Sprintf("expected a terminal midpoint panic, got %v", r))
				}
			}()
			colorTranscript(input, uint16(compat.GradientMidpoints), true)
		}()
		emit("terminal\t"+input, colorTranscript(input, 0, true))
	}
	for _, input := range upstream {
		add(input, gradientFeatures|compat.ColorFunctions|compat.HexRGBA)
	}
	for _, input := range []string{
		"", "red", "0%", "invalid-gradient(red,blue)", "LINEAR-GRADIENT(IN HSL LONGER HUE,RED,BLUE)",
		"linear-gradient(red,\xff)", "linear-gradient(red, blue", "linear-gradient(red, blue) /*",
		"linear-gradient(red,calc(10px),blue)",
	} {
		add(input, gradientFeatures)
	}
	for _, name := range gradientNames {
		for _, stops := range []string{
			"", "red", "red,", "to right", "to top,", "to top,blue", ",", ",red", "red blue", "red,unknown", "red,,blue", "var(--stops)", "red,var(--x),blue", "red 12% 13% 14%,blue", "red,30% blue", "red,20%", "red,foo(),blue",
			"red 0%,green .009%,blue 0%", "red 0%,green .01%,blue 0%", "red 0%,green .011%,blue 0%", "red 0%,green 50%,blue 100%", "red 0px, green 4px,blue 10px", "red 0,green 0,blue 0", "red -1%,blue 99%", "red 1%,blue 101%",
			"red 0% 25%,red 50%,red 75%,red 100%", "red 10%,red 20%,25%,red 30%,red 40%", "red 10%,20%,red 30%", "red 0deg,blue 1turn", "red 100grad,blue 3.14rad",
			"red,1px,blue", "red 10px,20px,blue 30px", "red 10px,20px,blue 30%", "red 10%,20px,blue 30px", "red 1,2,blue 3", "red 0,0%,blue", "red 80%,30%,blue 10%",
			"red -10%, 10%,green,blue, 80%, black", "red,10%,green,blue,yellow,black", "red,green,blue,20%,pink", "red 10%,green,blue,30%,pink 60%",
			"red 0%,0%,blue 100%", "red 0%,.001%,blue 100%", "red 0%,99.999%,blue 100%", "red 0%,100%,blue 100%", "red,101%,blue", "red,-1%,blue",
			"red,1e309%,blue", "red 1e309deg,blue", "red 1e309px,blue", "red 1e309%,blue", "red 1e309,blue",
			"red calc(10px) calc(30%),blue", "rgb(var(--r) 0 0),50%,blue", "color-mix(in srgb, red, blue),10%,blue", "red,25%,rgb(from blue r g b)", "red 25%,blue 25%,yellow 25%",
		} {
			add(name+"("+stops+")", gradientFeatures)
		}
		for _, space := range append(colorProfiles, "hsl", "hwb", "lab", "lch", "oklab", "oklch") {
			methods := []string{""}
			switch space {
			case "hsl", "hwb", "lch", "oklch":
				methods = append(methods, " shorter hue", " longer hue", " increasing hue", " decreasing hue")
			}
			for _, method := range methods {
				add(name+"(in "+space+method+",#f008 10%,#33ce 90%)", compat.GradientInterpolation|compat.ColorFunctions|compat.HexRGBA)
			}
		}
		for _, body := range []string{
			"in xyz,red 2px,green,blue 80%", "in lab,red 0px,green,blue 100%", "in hsl,red 10%,green,blue 3px,white 5em", "in oklch,red 20px,blue 0%,green 50%",
			"in xyz,red 1em,green,20%,blue 90%", "in lab,red 10%,20%,green,blue 90px", "in srgb-linear,red 2px,green,blue,yellow,black 50%",
			"in srgb,red 0deg,blue .5turn", "in hsl,red 0,blue 100%", "in hwb,red 10deg,20grad,blue 1turn", "in xyz,red 0px,blue 1turn",
			"in lch,transparent,red", "in hsl,black,white", "in hsl,red,blue,red", "in oklab,#11223300,#ddeeff00",
			"in lab,red,0%,blue", "in hsl,red,100%,blue", "in oklab,red 0%,25%,green 50% 60%,blue 100%", "in srgb,red 1%,1%,blue 1%",
			"to top in lab,red,blue", "in oklch longer hue to right,red,blue", "circle in xyz at center,red,blue", "from 30deg in hsl longer hue at 50% 50%,red,blue",
			"in,red,blue", "in 5,red,blue", "in unknown,red,blue", "in hsl bad hue,red,blue", "in hsl 1 hue,red,blue", "in lab shorter hue,red,blue", "in hsl longer,red,blue", "in hsl shorter not-hue,red,blue", "in srgb,red 0% 10%,blue 70% 80%",
			"oklab(.6 -.2 .1),blue", "color(display-p3 1 0 .3 / .5),red", "in lab,oklch(.6 .4 70 / 0),color(rec2020 .2 0 1 / 50%)",
		} {
			add(name+"("+body+")", gradientFeatures|compat.ColorFunctions|compat.HexRGBA)
		}
	}
}

// Direct probes preserve low bits that rounding RGB to bytes can hide.
func colorMathCases(emit func(string, string)) {
	check := func(a, b, c float64) {
		x, y, z := helpers.NewF64(a), helpers.NewF64(b), helpers.NewF64(c)
		var s strings.Builder
		push := func(r, g, b F64) { fmt.Fprintf(&s, "%016x%016x%016x ", colorBits(r), colorBits(g), colorBits(b)) }
		push(hslToRgb(x, y, z))
		push(hwbToRgb(x, y, z))
		fmt.Fprintf(&s, "%016x %d %s ", colorBits(hueToRgb(x, y, z)), floatToByte(c), floatToStringForColor(c))
		for method := shorterHue; method <= decreasingHue; method++ {
			fmt.Fprintf(&s, "%016x ", colorBits(interpolateHues(x, y, z, method)))
		}
		for space := colorSpace_a98_rgb; space <= colorSpace_xyz_d65; space++ {
			push(premultiply(x, y, x, z, space))
			push(unpremultiply(x, y, x, z, space))
		}
		emit(fmt.Sprintf("math\t%x\t%x\t%x", colorBits(x), colorBits(y), colorBits(z)), s.String())
	}
	negZero := math.Copysign(0, -1)
	for _, v := range []float64{-1, 0, 1.0 / 6, 0.5, 2.0 / 3, 1, 1.5, 0.5 / 255, 254.5 / 255, 255.5 / 255, 0.0625, 0.1875, 1e20} {
		for _, t := range []float64{math.Nextafter(v, math.Inf(-1)), v, math.Nextafter(v, math.Inf(1))} {
			check(1e20, 0.125, t)
			check(negZero, 1, t)
			check(0, 0.1, t)
			check(0, negZero, t)
		}
	}
	for _, h := range []float64{-360, -181, -180, -179, -1, 0, 1, 90, 179, 180, 181, 359, 360, 361, 540, 720} {
		for _, t := range []float64{0, 0.125, 0.5, 0.875, 1} {
			check(h, 0, t)
			check(0, h, t)
		}
	}
}
