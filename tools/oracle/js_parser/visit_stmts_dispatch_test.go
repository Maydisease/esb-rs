package js_parser

func visitStmtsDispatchCases(emit func(string, string, string)) {
	for _, flags := range []string{"", "m"} {
		visit := func(src string) { emit("visit", flags, src) }

		// Check the three outcomes for a label reference: no declaration,
		// a non-loop declaration, and a loop declaration. A function boundary
		// stops the lookup and a nested declaration is a duplicate.
		for _, src := range []string{
			"break", "continue", "break x", "continue x", "x:break x", "x:continue x",
			"x:{break x}", "x:{continue x}", "x:x:break x", "x:y:x:break y",
			"x:while(1){continue x}", "x:do{continue x}while(0)", "x:for(;;)break x",
			"x:for(let a in b)continue x", "x:for(const a of b)continue x",
			"x:y:while(1){continue x;break y}", "x:if(y)break x;else a",
			"x:{let a=1}", "x:{var a=1}", "x:{}", "x:debugger",
			"outer:while(1){function f(){break outer}}", "outer:while(1){function f(){outer:break outer}}",
			"switch(1){case 1:break;default:continue}", "for(;;){switch(x){case 1:continue}}",
			"while(1){break}break", "for(;;){continue}continue", "while(0)while(1)break;continue",
			"with(x){y}", "'use strict';with(x){}", "'use strict'; x:function f(){}",
			"'use strict';if(x)function f(){}", "'use strict';implements:break implements",
			"'use strict';'\\1';", "'\\1';'use strict';",
			"return", "return 1", "export {};return 1", "import 'p';return 1",
		} {
			visit(src)
		}

		// Empty, one-child and multi-child blocks. Single statements are
		// handled differently depending on whether they need a lexical scope.
		for _, body := range []string{"", ";", "debugger", "x", "let x=1", "var x=1", "var a;var b", "const x=1", "function f(){}"} {
			for _, wrapper := range [][2]string{
				{"{{", "}}"}, {"if(x){", "}else;"}, {"try{", "}finally{}"},
				{"try{}catch{", "}"}, {"try{}catch(e){", "}finally{let x}"},
				{"try{}finally{", "}"}, {"try{x}catch(e){", "}finally{}"},
			} {
				visit(wrapper[0] + body + wrapper[1])
			}
		}
		for _, src := range []string{
			"try{try{a}finally{b}}catch(e){c}finally{d}",
			"try{a}catch({x,y:z}){x;z}", "try{a}catch([x,y]){x;y}",
			"try{a}catch({x=1}){x}", "try{a}catch({x,...y}){x;y}",
			"if(a)if(b)while(c)if(d)break;else continue;else x;else y",
			"if(0){while(a){if(1)break;else continue}}else if(1)for(;;)break",
			"while(a){outer:for(;;)if(b)break outer;else continue}",
			"for(var a=1 in b)break", "'use strict';for(var a=1 in b)break",
			"for(var a in b)break", "for(let a in b)break", "for(a in b)break",
			"for(a of b)break", "for(var a of b)break", "for(const a of b)break",
			"for(using a of b)break", "for(let [a] of b)break",
			"for(;;)break", "for(;0;)break", "for(;1;)break", "for(a;b;c)break",
			"let a;const b=1", "let [a]=b;const x=1", "const x=1,y=2,z='3'",
			"using a=null", "using a=null,b=x", "using a=x,b=null",
			"function f(){}", "function f(a){}", "function f(a,b){}", "function f([a]){}",
			"function f(a){return a}", "function f(a=1){return a}", "function f(a,b){return a}",
			"function f(a){debugger;return a}", "function f(...a){return a}",
			"function* f(a){return a}", "async function f(a){return a}",
			"function f(){}function f(a){return a}", "{function f(){}function f(a){return a}}",
		} {
			visit(src)
		}
	}
	for _, flags := range []string{"", "t"} {
		for _, src := range []string{
			"import 'x'", "import a from 'x'", "import * as a from 'x'", "import a,* as b from 'x'",
			"import a,{b,c as d} from 'x'", "import {} from 'x'", "export {}",
			"export {a}", "let a;export {x,a,y,a as z}", "export {a,b as c} from 'x'",
			"export * from 'x'", "export * as a from 'x'", "export default 1",
			"export default function(){}", "export default function f(){}", "export default class{}",
		} {
			emit("visit", flags, src)
		}
	}
	for _, src := range []string{
		"interface X{}; export default X", "type X=number;export {X}", "type X=number;const y=1",
		"export = 1", "export = x; var y=2", "const x=0;export = x;debugger",
	} {
		emit("visit", "t", src)
	}
	for _, flags := range []string{"B", "Bm"} {
		for _, src := range []string{
			"var a", "{var a}", "{var a=1,b,c=2}", "{var [x,y]=a}", "if(x)var a=1;else var b",
			"for(var a;;)break", "for(var a=1;;)break", "for(var a=1,b,c=2;;)break",
			"for(var x in y)break", "for(var x=1 in y)break", "for(var x of y)break",
			"for(var [x] of y)break", "for(var {x} of y)break",
			"if(x){function f(){}}", "function f(){{var x=1}}", "function f(){for(var x of y)break}",
		} {
			emit("visit", flags, src)
		}
	}
	for _, src := range []string{"await using x=y", "for await(const x of y)break", "for(await using x of y)break", "if(0)for await(var x of y)break"} {
		emit("visit", "f", src)
	}
}
