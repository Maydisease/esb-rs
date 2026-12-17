// The Go side of the AST memory model experiment. The Rust side is in
// "prototypes/ast_models" and the two must be kept in sync.
//
// This runs a small structure-only parser on top of the real lexer. It only
// understands nesting, unary and binary operators, and calls, which is enough
// to build a tree with about as many nodes as a real AST would have. The
// nodes are laid out the way esbuild's "js_ast" nodes are: every expression
// is an interface holding a pointer to a separately allocated struct.
package main

import (
	"fmt"
	"os"
	"runtime"
	"runtime/debug"
	"sort"
	"time"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
)

type Expr struct {
	Data E
	Loc  logger.Loc
}

type E interface{ isExpr() }

type Ref struct {
	SourceIndex uint32
	InnerIndex  uint32
}

type EIdentifier struct{ Ref Ref }
type ENumber struct{ Value float64 }
type EString struct{ Value []uint16 }
type EUnary struct {
	Value Expr
	Op    js_lexer.T
}
type EBinary struct {
	Left  Expr
	Right Expr
	Op    js_lexer.T
}
type EList struct {
	Items    []Expr
	CloseLoc logger.Loc
}

func (*EIdentifier) isExpr() {}
func (*ENumber) isExpr()     {}
func (*EString) isExpr()     {}
func (*EUnary) isExpr()      {}
func (*EBinary) isExpr()     {}
func (*EList) isExpr()       {}

type parser struct {
	lexer      js_lexer.Lexer
	identCount uint32
}

func isCloser(t js_lexer.T) bool {
	return t == js_lexer.TCloseParen || t == js_lexer.TCloseBracket || t == js_lexer.TCloseBrace || t == js_lexer.TEndOfFile
}

func isBinary(t js_lexer.T) bool {
	if t < js_lexer.TAmpersand || t > js_lexer.TSlashEquals {
		return false
	}
	switch t {
	case js_lexer.TCloseBrace, js_lexer.TCloseBracket, js_lexer.TCloseParen, js_lexer.TOpenBrace, js_lexer.TOpenBracket,
		js_lexer.TOpenParen, js_lexer.TSemicolon, js_lexer.TComma, js_lexer.TAt, js_lexer.TTilde, js_lexer.TExclamation,
		js_lexer.TDotDotDot, js_lexer.TPlusPlus, js_lexer.TMinusMinus:
		return false
	}
	return true
}

// Keywords that are followed by an expression. These are treated as prefix
// operators so that a slash after one of them starts a regular expression.
func isPrefixKeyword(t js_lexer.T) bool {
	switch t {
	case js_lexer.TReturn, js_lexer.TTypeof, js_lexer.TCase, js_lexer.TDo, js_lexer.TElse, js_lexer.TIn, js_lexer.TInstanceof,
		js_lexer.TNew, js_lexer.TThrow, js_lexer.TVoid, js_lexer.TDelete:
		return true
	}
	return false
}

func closerFor(t js_lexer.T) js_lexer.T {
	switch t {
	case js_lexer.TOpenParen:
		return js_lexer.TCloseParen
	case js_lexer.TOpenBracket:
		return js_lexer.TCloseBracket
	}
	return js_lexer.TCloseBrace
}

func (p *parser) ident(loc logger.Loc) Expr {
	p.identCount++
	return Expr{Data: &EIdentifier{Ref: Ref{InnerIndex: p.identCount}}, Loc: loc}
}

// Parses items up to (but not including) the next closing token
func (p *parser) parseItems() []Expr {
	var items []Expr
	for !isCloser(p.lexer.Token) {
		items = append(items, p.parseItem())
	}
	return items
}

func (p *parser) parseGroup(loc logger.Loc, closer js_lexer.T) Expr {
	items := p.parseItems()
	closeLoc := p.lexer.Loc()
	if p.lexer.Token == closer {
		p.lexer.Next()
	}
	return Expr{Data: &EList{Items: items, CloseLoc: closeLoc}, Loc: loc}
}

func (p *parser) parsePrimary() Expr {
	loc := p.lexer.Loc()
	t := p.lexer.Token

	switch t {
	case js_lexer.TOpenParen, js_lexer.TOpenBracket, js_lexer.TOpenBrace:
		p.lexer.Next()
		return p.parseGroup(loc, closerFor(t))

	case js_lexer.TNumericLiteral:
		value := p.lexer.Number
		p.lexer.Next()
		return Expr{Data: &ENumber{Value: value}, Loc: loc}

	case js_lexer.TStringLiteral, js_lexer.TNoSubstitutionTemplateLiteral:
		value := p.lexer.StringLiteral()
		p.lexer.Next()
		return Expr{Data: &EString{Value: value}, Loc: loc}

	case js_lexer.TTemplateHead:
		parts := []Expr{{Data: &EString{Value: p.lexer.StringLiteral()}, Loc: loc}}
		for {
			p.lexer.Next()
			parts = append(parts, p.parseItems()...)
			if p.lexer.Token != js_lexer.TCloseBrace {
				break
			}
			p.lexer.RescanCloseBraceAsTemplateToken()
			parts = append(parts, Expr{Data: &EString{Value: p.lexer.StringLiteral()}, Loc: p.lexer.Loc()})
			if p.lexer.Token == js_lexer.TTemplateTail {
				p.lexer.Next()
				break
			}
		}
		return Expr{Data: &EList{Items: parts, CloseLoc: p.lexer.Loc()}, Loc: loc}

	case js_lexer.TSlash, js_lexer.TSlashEquals:
		// A slash where an operand is expected is a regular expression
		p.lexer.ScanRegExp()
		p.lexer.Next()
		return Expr{Data: &EString{}, Loc: loc}

	case js_lexer.TSemicolon, js_lexer.TComma, js_lexer.TCloseParen, js_lexer.TCloseBracket, js_lexer.TCloseBrace:
		p.lexer.Next()
		return p.ident(loc)
	}

	if (t >= js_lexer.TPrivateIdentifier && !isPrefixKeyword(t)) || t == js_lexer.TBigIntegerLiteral || t == js_lexer.THashbang {
		p.lexer.Next()
		return p.ident(loc)
	}

	// Everything else is a prefix operator
	p.lexer.Next()
	if isCloser(p.lexer.Token) {
		return Expr{Data: &EUnary{Op: t, Value: p.ident(loc)}, Loc: loc}
	}
	return Expr{Data: &EUnary{Op: t, Value: p.parsePrimary()}, Loc: loc}
}

func (p *parser) parseItem() Expr {
	left := p.parsePrimary()
	for {
		t := p.lexer.Token
		loc := p.lexer.Loc()
		switch {
		case t == js_lexer.TPlusPlus || t == js_lexer.TMinusMinus:
			p.lexer.Next()
			left = Expr{Data: &EUnary{Op: t, Value: left}, Loc: loc}

		case t == js_lexer.TOpenParen || t == js_lexer.TOpenBracket:
			p.lexer.Next()
			args := p.parseGroup(loc, closerFor(t))
			left = Expr{Data: &EBinary{Op: t, Left: left, Right: args}, Loc: loc}

		case isBinary(t):
			p.lexer.Next()
			if isCloser(p.lexer.Token) {
				return Expr{Data: &EUnary{Op: t, Value: left}, Loc: loc}
			}
			right := p.parsePrimary()
			left = Expr{Data: &EBinary{Op: t, Left: left, Right: right}, Loc: loc}

		default:
			return left
		}
	}
}

func parse(source logger.Source) (root Expr, ok bool) {
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	defer func() {
		if r := recover(); r != nil {
			if _, isLexerPanic := r.(js_lexer.LexerPanic); !isLexerPanic {
				panic(r)
			}
			for _, msg := range log.Done() {
				fmt.Fprint(os.Stderr, msg.String(logger.OutputOptions{IncludeSource: true}, logger.TerminalInfo{}))
			}
		}
	}()
	p := parser{lexer: js_lexer.NewLexer(log, source, config.TSOptions{})}
	var items []Expr
	for p.lexer.Token != js_lexer.TEndOfFile {
		items = append(items, p.parseItem())
	}
	return Expr{Data: &EList{Items: items}}, true
}

type stats struct {
	nodes    int
	checksum uint64
}

// This stands in for the parser's second pass, which resolves identifiers
// and rewrites expressions in place
func visit(expr Expr, s *stats) Expr {
	s.nodes++
	switch e := expr.Data.(type) {
	case *EIdentifier:
		e.Ref.SourceIndex = 1
		s.checksum = s.checksum*31 + uint64(e.Ref.InnerIndex)

	case *ENumber:
		s.checksum = s.checksum*31 + uint64(e.Value)

	case *EString:
		s.checksum = s.checksum*31 + uint64(len(e.Value))

	case *EUnary:
		e.Value = visit(e.Value, s)
		s.checksum = s.checksum*31 + uint64(e.Op)

	case *EBinary:
		e.Left = visit(e.Left, s)
		e.Right = visit(e.Right, s)
		s.checksum = s.checksum*31 + uint64(e.Op)

		// Constant folding
		if e.Op == js_lexer.TPlus {
			if left, ok := e.Left.Data.(*ENumber); ok {
				if right, ok := e.Right.Data.(*ENumber); ok {
					return Expr{Data: &ENumber{Value: left.Value + right.Value}, Loc: expr.Loc}
				}
			}
		}

	case *EList:
		for i, item := range e.Items {
			e.Items[i] = visit(item, s)
		}
		s.checksum = s.checksum*31 + uint64(len(e.Items))
	}
	return expr
}

// Finds the list with the most items (the first one, if there's a tie).
// Its items stand in for the top-level statements of a file.
func largestList(expr Expr, best **EList) {
	switch e := expr.Data.(type) {
	case *EUnary:
		largestList(e.Value, best)
	case *EBinary:
		largestList(e.Left, best)
		largestList(e.Right, best)
	case *EList:
		if *best == nil || len(e.Items) > len((*best).Items) {
			*best = e
		}
		for _, item := range e.Items {
			largestList(item, best)
		}
	}
}

// What the linker does to every top-level statement: make a new node that
// points at the existing one, leaving the original tree alone
func wrap(list *EList) Expr {
	wrapped := make([]Expr, len(list.Items))
	for i, item := range list.Items {
		wrapped[i] = Expr{Data: &EUnary{Op: js_lexer.TExclamation, Value: item}, Loc: item.Loc}
	}
	return Expr{Data: &EList{Items: wrapped}}
}

func ms(d time.Duration) float64 { return float64(d.Microseconds()) / 1000 }

func bench(label string, source logger.Source) {
	const runs = 15
	var build, visitTime, wrapTime []time.Duration
	var s stats
	var mem runtime.MemStats
	statements := 0
	for i := 0; i < runs; i++ {
		runtime.GC()
		runtime.ReadMemStats(&mem)
		before := mem.TotalAlloc

		start := time.Now()
		root, ok := parse(source)
		build = append(build, time.Since(start))
		if !ok {
			panic("the lexer reported a syntax error")
		}

		s = stats{}
		start = time.Now()
		root = visit(root, &s)
		visitTime = append(visitTime, time.Since(start))

		var list *EList
		largestList(root, &list)
		start = time.Now()
		wrapped := wrap(list)
		wrapTime = append(wrapTime, time.Since(start))
		runtime.KeepAlive(wrapped)
		statements = len(list.Items)

		runtime.ReadMemStats(&mem)
		if i == runs-1 {
			fmt.Printf("%-28s nodes=%d checksum=%d statements=%d allocated=%.0fMB\n", label, s.nodes, s.checksum, statements,
				float64(mem.TotalAlloc-before)/(1024*1024))
		}
	}
	for _, times := range [][]time.Duration{build, visitTime, wrapTime} {
		sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
	}
	fmt.Printf("%-28s build=%.1fms visit=%.1fms wrap=%.3fms\n", "", ms(build[0]), ms(visitTime[0]), ms(wrapTime[0]))
}

func main() {
	bytes, err := os.ReadFile(os.Args[1])
	if err != nil {
		panic(err)
	}
	source := logger.Source{Contents: string(bytes)}
	bench("go", source)

	// This is what the esbuild CLI does for a single build
	debug.SetGCPercent(-1)
	bench("go (GC disabled)", source)
}
