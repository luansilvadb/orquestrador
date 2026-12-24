// O que há num projeto em Go e quem usa quem, segundo o próprio compilador (go/types). A Saúde o roda com `go run`, e ele só lê:
// recebe as pastas dos módulos e escreve em JSON os fatos de cada pacote. O que eles querem dizer se decide em Rust (`ligar.rs`).
// Só precisa do que vem com o Go.

//go:build go1.22

package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"go/ast"
	"go/importer"
	"go/parser"
	"go/token"
	"go/types"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"unicode"
)

// O que o `go list` diz de um pacote.
type pacote struct {
	Dir, ImportPath, Name, ForTest, Export string
	Standard                               bool
	GoFiles, CgoFiles                      []string
	Imports, Deps                          []string
	ImportMap                              map[string]string
	Module                                 *struct {
		Path, Dir string
		Main      bool
	}
	Error *struct{ Err string }
}

// O que se leu de um pacote. No de uma biblioteca, só o que ela pode chamar sem que se veja.
type lido struct {
	Caminho string `json:"caminho"`
	Nome    string `json:"nome"`
	// Vazio, o pacote não é do projeto.
	Modulo string `json:"modulo"`
	// O pacote que os testes daqui provam.
	Prova   string   `json:"prova"`
	Importa []string `json:"importa"`
	// Se há C no meio: as posições que o compilador dá podem ser de outro arquivo.
	ComC bool `json:"com_c"`
	// Se vem com o Go, e se o programa o usa, e não só os testes.
	DoGo       bool `json:"do_go"`
	NoPrograma bool `json:"no_programa"`
	// Os métodos que as interfaces pedem, e as palavras dos textos.
	Pedidos  []string `json:"pedidos"`
	Palavras []string `json:"palavras"`
	// Os tipos cujos campos se leem sem dizer o nome: os comparados, todos; os expostos, só os que se veem de fora do pacote.
	Comparados []string   `json:"comparados"`
	Expostos   []string   `json:"expostos"`
	Arquivos   []*arquivo `json:"arquivos"`
	Escritos   []*escrito `json:"escritos"`
}

type arquivo struct {
	Nome   string `json:"nome"`
	Gerado bool   `json:"gerado"`
	// Se passa pelos métodos de um tipo sem dizer o nome.
	Reflete bool `json:"reflete"`
	// Os comentários que são ordens, ao compilador ou a um gerador.
	Ordens []string `json:"ordens"`
}

// Algo escrito fora de tudo: uma função, um método, um tipo, uma variável ou uma constante.
type escrito struct {
	Especie string `json:"especie"`
	Nome    string `json:"nome"`
	// Quem ele é para o compilador, o mesmo em todo pacote.
	Chave string `json:"chave"`
	// No método e no campo, o tipo dele.
	De string `json:"de"`
	// A posição em `Arquivos`.
	Arquivo int `json:"arquivo"`
	Linha   int `json:"linha"`
	// Os da mesma declaração têm o mesmo número.
	Grupo int `json:"grupo"`
	// Se é uma função escrita noutra linguagem.
	SemCorpo bool `json:"sem_corpo"`
	// Se o valor é a posição na declaração (`iota`).
	Conta bool `json:"conta"`
	// O que calcular o valor faz além de criá-lo: a função que chama, ou a operação.
	Faz []string `json:"faz"`
	Usa []string `json:"usa"`
	// Os campos a que dá valor.
	Preenche []string `json:"preenche"`
	// O que só o tipo de uma variável usa: `Interface`, em `var _ Interface = Tipo{}`.
	UsaNoTipo []string `json:"usa_no_tipo"`
	// Do campo: se guarda só um valor, que não segura nada, e se tem uma etiqueta, que se lê com o programa rodando.
	SoValor  bool `json:"so_valor"`
	Etiqueta bool `json:"etiqueta"`
}

type leitura struct {
	lidos []*lido
	trava sync.Mutex
}

func main() {
	l := &leitura{}
	for _, modulo := range os.Args[1:] {
		if err := l.modulo(modulo); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	}
	raiz, _ := os.Getwd()
	for _, p := range l.lidos {
		for _, a := range p.Arquivos {
			if daqui, err := filepath.Rel(raiz, a.Nome); err == nil {
				a.Nome = daqui
			}
			a.Nome = filepath.ToSlash(a.Nome)
		}
	}
	if err := json.NewEncoder(os.Stdout).Encode(l.lidos); err != nil {
		os.Exit(1)
	}
}

func chaves(conjunto map[string]bool) []string {
	lista := make([]string, 0, len(conjunto))
	for chave := range conjunto {
		lista = append(lista, chave)
	}
	return lista
}

func (l *leitura) modulo(dir string) error {
	campos := "Dir,ImportPath,Name,ForTest,Export,Standard,GoFiles,CgoFiles,Imports,Deps,ImportMap,Module,Error"
	cmd := exec.Command("go", "list", "-e", "-export", "-deps", "-test", "-json="+campos, "./...")
	cmd.Dir = dir
	var erros bytes.Buffer
	cmd.Stderr = &erros
	saida, err := cmd.Output()
	if err != nil {
		return motivo(erros.String())
	}
	todos, doPrograma := map[string]*pacote{}, map[string]bool{}
	var nossos, deles []*pacote
	for lista := json.NewDecoder(bytes.NewReader(saida)); ; {
		p := new(pacote)
		if err := lista.Decode(p); err == io.EOF {
			break
		} else if err != nil {
			return err
		}
		if p.Error != nil {
			return motivo(p.Error.Err)
		}
		todos[p.ImportPath] = p
		if p.Module != nil && p.Module.Main {
			nossos = append(nossos, p)
			for _, dep := range p.Deps {
				doPrograma[dep] = doPrograma[dep] || p.ForTest == "" && !strings.HasSuffix(p.ImportPath, ".test")
			}
		} else {
			deles = append(deles, p)
		}
	}

	var espera sync.WaitGroup
	vagas := make(chan bool, max(1, runtime.GOMAXPROCS(0)))
	var falha error
	fazer := func(f func() error) {
		vagas <- true
		espera.Add(1)
		go func() {
			defer func() { <-vagas; espera.Done() }()
			if err := f(); err != nil {
				l.trava.Lock()
				falha = err
				l.trava.Unlock()
			}
		}()
	}
	for _, p := range deles {
		if p.ForTest == "" && p.ImportPath != "unsafe" {
			fazer(func() error { return l.biblioteca(p, doPrograma[p.ImportPath]) })
		}
	}
	for _, p := range nossos {
		// O pacote com os testes dele já traz tudo o que há no pacote sem eles.
		sozinho := p.ForTest == "" && todos[p.ImportPath+" ["+p.ImportPath+".test]"] == nil && !strings.HasSuffix(p.ImportPath, ".test")
		dele := p.ForTest != "" && (caminho(p.ImportPath) == p.ForTest || caminho(p.ImportPath) == p.ForTest+"_test")
		if sozinho || dele {
			fazer(func() error { return l.pacote(p, todos) })
		}
	}
	espera.Wait()
	return falha
}

// A primeira linha que diz algo.
func motivo(erros string) error {
	for _, linha := range strings.Split(erros, "\n") {
		if linha = strings.TrimSpace(linha); linha != "" && !strings.HasPrefix(linha, "#") {
			return errors.New(linha)
		}
	}
	return errors.New("o go list falhou")
}

// O caminho do pacote, sem dizer de que teste é.
func caminho(importado string) string {
	caminho, _, _ := strings.Cut(importado, " [")
	return caminho
}

func ler(p *pacote, fset *token.FileSet, modo parser.Mode) ([]*ast.File, error) {
	var arquivos []*ast.File
	for _, nome := range append(append([]string{}, p.GoFiles...), p.CgoFiles...) {
		if !filepath.IsAbs(nome) {
			nome = filepath.Join(p.Dir, nome)
		}
		arquivo, err := parser.ParseFile(fset, nome, nil, modo)
		if err != nil {
			return nil, err
		}
		arquivos = append(arquivos, arquivo)
	}
	return arquivos, nil
}

func (l *leitura) guardar(p *lido) {
	l.trava.Lock()
	defer l.trava.Unlock()
	l.lidos = append(l.lidos, p)
}

func (l *leitura) biblioteca(p *pacote, noPrograma bool) error {
	fset := token.NewFileSet()
	arquivos, err := ler(p, fset, parser.SkipObjectResolution)
	if err != nil {
		return err
	}
	pedidos, daqui := map[string]bool{}, &lido{Caminho: p.ImportPath, Nome: p.Name, DoGo: p.Standard, NoPrograma: noPrograma}
	for _, a := range arquivos {
		pedir(a, pedidos)
		daqui.Arquivos = append(daqui.Arquivos, &arquivo{Nome: fset.File(a.Package).Name(), Reflete: passaPelosMetodos(a)})
	}
	daqui.Pedidos = chaves(pedidos)
	l.guardar(daqui)
	return nil
}

func pedir(arquivo *ast.File, pedidos map[string]bool) {
	ast.Inspect(arquivo, func(n ast.Node) bool {
		if i, ok := n.(*ast.InterfaceType); ok {
			for _, metodo := range i.Methods.List {
				for _, nome := range metodo.Names {
					pedidos[nome.Name] = true
				}
			}
		}
		return true
	})
}

// Se o arquivo usa os métodos de um tipo pelo número, ou por um nome que só se sabe rodando.
func passaPelosMetodos(arquivo *ast.File) bool {
	reflete := false
	for _, i := range arquivo.Imports {
		reflete = reflete || i.Path.Value == `"reflect"`
	}
	achou := false
	ast.Inspect(arquivo, func(n ast.Node) bool {
		chamada, ok := n.(*ast.CallExpr)
		if !ok || !reflete || len(chamada.Args) != 1 {
			return !achou
		}
		if s, ok := chamada.Fun.(*ast.SelectorExpr); ok {
			_, escrito := chamada.Args[0].(*ast.BasicLit)
			achou = achou || s.Sel.Name == "Method" || s.Sel.Name == "MethodByName" && !escrito
		}
		return !achou
	})
	return achou
}

// Um pacote do projeto, enquanto se lê.
type leitor struct {
	*lido
	fset     *token.FileSet
	info     *types.Info
	palavras map[string]bool
	grupos   int
	// O que se guarda em `Comparados` e `Expostos`.
	comparados, expostos map[types.Type]bool
}

func (g *leitura) pacote(p *pacote, todos map[string]*pacote) error {
	daqui := &lido{Caminho: caminho(p.ImportPath), Nome: p.Name, Modulo: p.Module.Path, Prova: p.ForTest, NoPrograma: true, ComC: len(p.CgoFiles) > 0}
	for _, importado := range p.Imports {
		daqui.Importa = append(daqui.Importa, caminho(importado))
	}
	l := &leitor{lido: daqui, fset: token.NewFileSet(), palavras: map[string]bool{}, comparados: map[types.Type]bool{}, expostos: map[types.Type]bool{}}
	arquivos, err := ler(p, l.fset, parser.ParseComments|parser.SkipObjectResolution)
	if err != nil {
		return err
	}
	l.info = &types.Info{
		Uses: map[*ast.Ident]types.Object{}, Defs: map[*ast.Ident]types.Object{},
		Types: map[ast.Expr]types.TypeAndValue{}, Instances: map[*ast.Ident]types.Instance{},
	}
	compilados := importer.ForCompiler(l.fset, "gc", func(caminho string) (io.ReadCloser, error) {
		if q := todos[caminho]; q != nil && q.Export != "" {
			return os.Open(q.Export)
		}
		return nil, fmt.Errorf("falta o pacote %s", caminho)
	})
	trazer := func(caminho string) (*types.Package, error) {
		if caminho == "unsafe" {
			return types.Unsafe, nil
		}
		if outro, ok := p.ImportMap[caminho]; ok {
			caminho = outro
		}
		return compilados.Import(caminho)
	}
	config := types.Config{Importer: traz(trazer), FakeImportC: true, Sizes: types.SizesFor("gc", runtime.GOARCH)}
	if _, err := config.Check(caminho(p.ImportPath), l.fset, arquivos, l.info); err != nil {
		return err
	}
	pedidos := map[string]bool{}
	for i, a := range arquivos {
		pedir(a, pedidos)
		l.Arquivos = append(l.Arquivos, &arquivo{Nome: l.fset.File(a.Package).Name(), Gerado: ast.IsGenerated(a), Reflete: passaPelosMetodos(a), Ordens: ordens(a)})
		for _, d := range a.Decls {
			l.grupos++
			l.declaracao(d, i)
		}
		l.expostosEm(a)
	}
	for _, instancia := range l.info.Instances {
		for i := range instancia.TypeArgs.Len() {
			l.abrir(instancia.TypeArgs.At(i))
		}
	}
	l.Comparados, l.Expostos = nomeados(l.comparados), nomeados(l.expostos)
	l.Pedidos, l.Palavras = chaves(pedidos), chaves(l.palavras)
	g.guardar(daqui)
	return nil
}

type traz func(string) (*types.Package, error)

func (t traz) Import(caminho string) (*types.Package, error) { return t(caminho) }

func ordens(arquivo *ast.File) (ordens []string) {
	for _, grupo := range arquivo.Comments {
		for _, c := range grupo.List {
			if strings.HasPrefix(c.Text, "//go:") || strings.HasPrefix(c.Text, "//export ") || strings.HasPrefix(c.Text, "//line ") {
				ordens = append(ordens, c.Text)
			}
		}
	}
	return ordens
}

func (l *leitor) novo(especie string, nome *ast.Ident, arquivo int) *escrito {
	e := &escrito{Especie: especie, Nome: nome.Name, Arquivo: arquivo, Linha: l.fset.Position(nome.Pos()).Line, Grupo: l.grupos}
	e.Chave, e.De = l.chaveDe(l.info.Defs[nome])
	l.Escritos = append(l.Escritos, e)
	return e
}

func (l *leitor) declaracao(d ast.Decl, arquivo int) {
	if f, ok := d.(*ast.FuncDecl); ok {
		e := l.novo("funcao", f.Name, arquivo)
		e.SemCorpo = f.Body == nil
		e.Usa, e.Preenche = l.usos(f)
		return
	}
	declarados, ok := d.(*ast.GenDecl)
	if !ok {
		return
	}
	var anterior *ast.ValueSpec
	for _, s := range declarados.Specs {
		switch s := s.(type) {
		case *ast.TypeSpec:
			e := l.novo("tipo", s.Name, arquivo)
			e.Usa, _ = l.usos(s)
			if estrutura, ok := s.Type.(*ast.StructType); ok {
				l.campos(s.Name.Name, estrutura, arquivo)
			}
		case *ast.ValueSpec:
			// A constante sem valor repete a conta da anterior.
			if declarados.Tok == token.CONST && len(s.Values) == 0 && anterior != nil {
				s = &ast.ValueSpec{Names: s.Names, Type: anterior.Type, Values: anterior.Values}
			}
			anterior = s
			l.valores(declarados.Tok.String(), s, arquivo)
		}
	}
}

// Os campos com nome. O tipo embutido se usa pelo que ele tem.
func (l *leitor) campos(de string, s *ast.StructType, arquivo int) {
	for _, campo := range s.Fields.List {
		for _, nome := range campo.Names {
			e := l.novo("campo", nome, arquivo)
			e.De, e.SoValor, e.Etiqueta = de, soValor(l.info.Types[campo.Type].Type), campo.Tag != nil
		}
	}
}

func soValor(t types.Type) bool {
	switch u := t.Underlying().(type) {
	case *types.Basic:
		return u.Kind() != types.UnsafePointer
	case *types.Slice:
		return soValor(u.Elem())
	case *types.Map:
		return soValor(u.Key()) && soValor(u.Elem())
	case *types.Pointer:
		_, ok := u.Elem().Underlying().(*types.Basic)
		return ok
	}
	// Um instante: o que ele guarda não é de ninguém.
	n, ok := types.Unalias(t).(*types.Named)
	return ok && n.Obj().Pkg() != nil && n.Obj().Pkg().Path() == "time" && n.Obj().Name() == "Time"
}

func (l *leitor) valores(especie string, s *ast.ValueSpec, arquivo int) {
	var faz, usa, preenche, usaNoTipo []string
	conta := false
	for _, v := range s.Values {
		faz = append(faz, l.faz(v)...)
		daqui, dados := l.usos(v)
		usa, preenche = append(usa, daqui...), append(preenche, dados...)
		ast.Inspect(v, func(n ast.Node) bool {
			i, ok := n.(*ast.Ident)
			conta = conta || ok && i.Name == "iota"
			return !conta
		})
	}
	if s.Type != nil {
		usaNoTipo, _ = l.usos(s.Type)
	}
	for _, nome := range s.Names {
		e := l.novo(especie, nome, arquivo)
		e.Conta, e.Faz, e.Usa, e.Preenche, e.UsaNoTipo = conta, faz, usa, preenche, usaNoTipo
	}
}

// O que calcular o valor faz além de criá-lo: as funções que chama, pelo nome inteiro, e as operações que esperam ou podem falhar.
func (l *leitor) faz(e ast.Expr) (faz []string) {
	cada := func(es ...ast.Expr) {
		for _, e := range es {
			faz = append(faz, l.faz(e)...)
		}
	}
	switch e := e.(type) {
	case nil, *ast.BasicLit, *ast.Ident, *ast.FuncLit, *ast.ArrayType, *ast.MapType, *ast.ChanType, *ast.StructType, *ast.FuncType, *ast.InterfaceType:
	case *ast.CompositeLit:
		cada(e.Elts...)
	case *ast.KeyValueExpr:
		cada(e.Key, e.Value)
	case *ast.ParenExpr:
		cada(e.X)
	case *ast.BinaryExpr:
		cada(e.X, e.Y)
	case *ast.SelectorExpr:
		cada(e.X)
	case *ast.UnaryExpr:
		if cada(e.X); e.Op == token.ARROW {
			faz = append(faz, "<-")
		}
	case *ast.CallExpr:
		if cada(e.Args...); !l.info.Types[e.Fun].IsType() && !l.info.Types[e.Fun].IsBuiltin() {
			faz = append(faz, l.chamada(e.Fun))
		}
	default:
		faz = append(faz, fmt.Sprintf("%T", e))
	}
	return faz
}

// A função de um pacote pelo nome inteiro. De outra, só que é uma chamada.
func (l *leitor) chamada(e ast.Expr) string {
	if s, ok := e.(*ast.SelectorExpr); ok {
		if f := l.info.Uses[s.Sel]; f != nil && f.Pkg() != nil {
			return f.Pkg().Path() + "." + f.Name()
		}
	}
	return "()"
}

// Tudo o que `em` usa e está escrito fora de tudo, e os campos a que só dá valor.
func (l *leitor) usos(em ast.Node) (usa, preenche []string) {
	usados, dados, soDaValor := map[string]bool{}, map[string]bool{}, map[*ast.Ident]bool{}
	ast.Inspect(em, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.Ident:
			if chave, _ := l.chaveDe(l.info.Uses[n]); chave != "" && soDaValor[n] {
				dados[chave] = true
			} else if chave != "" {
				usados[chave] = true
			}
		case *ast.AssignStmt:
			for _, e := range n.Lhs {
				if s, ok := e.(*ast.SelectorExpr); ok && n.Tok == token.ASSIGN {
					soDaValor[s.Sel] = true
				}
			}
		case *ast.CompositeLit:
			estrutura, ok := l.estrutura(n)
			for i, e := range n.Elts {
				if par, comNome := e.(*ast.KeyValueExpr); ok && comNome {
					if nome, ok := par.Key.(*ast.Ident); ok {
						soDaValor[nome] = true
					}
				} else if ok {
					// Sem o nome, o que conta é a posição: tirar um campo muda a dos outros.
					usados[l.chaveDoCampo(estrutura.Field(i))] = true
				}
			}
		case *ast.BasicLit:
			if n.Kind == token.STRING {
				for _, palavra := range strings.FieldsFunc(n.Value, func(c rune) bool { return !unicode.IsLetter(c) && !unicode.IsDigit(c) && c != '_' }) {
					l.palavras[palavra] = true
				}
			}
		}
		return true
	})
	return chaves(usados), chaves(dados)
}

func (l *leitor) estrutura(literal *ast.CompositeLit) (*types.Struct, bool) {
	t := l.info.Types[literal].Type
	if t == nil {
		return nil, false
	}
	if p, ok := t.Underlying().(*types.Pointer); ok {
		t = p.Elem()
	}
	estrutura, ok := t.Underlying().(*types.Struct)
	return estrutura, ok
}

// Marca o que vira uma interface, se compara ou se converte: quem recebe pode ler todos os campos sem dizer o nome.
func (l *leitor) expostosEm(arquivo *ast.File) {
	var funcoes []*types.Signature
	var abertos []ast.Node
	tipo := func(e ast.Expr) types.Type {
		if v, ok := l.info.Types[e]; ok {
			return v.Type
		}
		if nome, ok := e.(*ast.Ident); ok {
			if o := l.info.ObjectOf(nome); o != nil {
				return o.Type()
			}
		}
		return nil
	}
	// Os valores de `de`, cada um no lugar que `para` diz.
	passar := func(para func(int) types.Type, de []ast.Expr) {
		if len(de) == 1 {
			if varios, ok := tipo(de[0]).(*types.Tuple); ok {
				for i := range varios.Len() {
					l.virar(para(i), varios.At(i).Type())
				}
				return
			}
		}
		for i, e := range de {
			l.virar(para(i), tipo(e))
		}
	}
	ast.Inspect(arquivo, func(n ast.Node) bool {
		if n == nil {
			switch abertos[len(abertos)-1].(type) {
			case *ast.FuncDecl, *ast.FuncLit:
				funcoes = funcoes[:len(funcoes)-1]
			}
			abertos = abertos[:len(abertos)-1]
			return true
		}
		abertos = append(abertos, n)
		switch n := n.(type) {
		case *ast.FuncDecl:
			f, _ := l.info.Defs[n.Name].Type().(*types.Signature)
			funcoes = append(funcoes, f)
		case *ast.FuncLit:
			f, _ := tipo(n).(*types.Signature)
			funcoes = append(funcoes, f)
		case *ast.ReturnStmt:
			volta := funcoes[len(funcoes)-1].Results()
			passar(func(i int) types.Type { return volta.At(i).Type() }, n.Results)
		case *ast.CallExpr:
			if v := l.info.Types[n.Fun]; v.IsType() && len(n.Args) == 1 {
				l.virar(v.Type, tipo(n.Args[0]))
			} else if f, ok := v.Type.Underlying().(*types.Signature); ok {
				passar(func(i int) types.Type { return parametro(f, i, n.Ellipsis.IsValid()) }, n.Args)
			}
		case *ast.AssignStmt:
			if n.Tok == token.ASSIGN {
				passar(func(i int) types.Type { return tipo(n.Lhs[i]) }, n.Rhs)
			}
		case *ast.ValueSpec:
			if n.Type != nil {
				passar(func(int) types.Type { return tipo(n.Type) }, n.Values)
			}
		case *ast.SendStmt:
			if c, ok := tipo(n.Chan).Underlying().(*types.Chan); ok {
				l.virar(c.Elem(), tipo(n.Value))
			}
		case *ast.RangeStmt:
			if n.Tok == token.ASSIGN {
				l.abrir(tipo(n.X))
			}
		case *ast.CompositeLit:
			l.literal(n, tipo)
		case *ast.MapType:
			l.comparar(tipo(n.Key))
		case *ast.IndexExpr:
			if m, ok := tipo(n.X).Underlying().(*types.Map); ok {
				l.virar(m.Key(), tipo(n.Index))
			}
		case *ast.BinaryExpr:
			if n.Op == token.EQL || n.Op == token.NEQ {
				l.comparar(tipo(n.X))
				l.comparar(tipo(n.Y))
			}
		case *ast.CaseClause:
			for _, e := range n.List {
				if l.info.Types[e].IsValue() {
					l.comparar(tipo(e))
				}
			}
		}
		return true
	})
}

func parametro(f *types.Signature, i int, abre bool) types.Type {
	ultimo := f.Params().Len() - 1
	if !f.Variadic() || i < ultimo {
		if i > ultimo {
			return nil
		}
		return f.Params().At(i).Type()
	}
	resto := f.Params().At(ultimo).Type()
	if lista, ok := resto.Underlying().(*types.Slice); ok && !abre {
		return lista.Elem()
	}
	return resto
}

func (l *leitor) literal(n *ast.CompositeLit, tipo func(ast.Expr) types.Type) {
	estrutura, eEstrutura := l.estrutura(n)
	for i, e := range n.Elts {
		par, comNome := e.(*ast.KeyValueExpr)
		if comNome {
			e = par.Value
		}
		switch u := tipo(n).Underlying().(type) {
		case *types.Slice:
			l.virar(u.Elem(), tipo(e))
		case *types.Array:
			l.virar(u.Elem(), tipo(e))
		case *types.Map:
			l.virar(u.Key(), tipo(par.Key))
			l.virar(u.Elem(), tipo(e))
		default:
			if eEstrutura && comNome {
				l.virar(tipo(par.Key), tipo(e))
			} else if eEstrutura {
				l.virar(estrutura.Field(i).Type(), tipo(e))
			}
		}
	}
}

// Um valor do tipo `de` passa a ser do tipo `para`.
func (l *leitor) virar(para, de types.Type) {
	if para == nil || de == nil || types.Identical(para, de) {
		return
	}
	if types.IsInterface(para) {
		if !types.IsInterface(de) {
			l.abrir(de)
		}
		return
	}
	// De uma estrutura para outra: o campo de uma se lê pelo da outra. O ponteiro sem tipo lê qualquer uma.
	dentro := func(t types.Type) types.Type {
		if p, ok := t.Underlying().(*types.Pointer); ok {
			return p.Elem()
		}
		return t
	}
	para, de = dentro(para), dentro(de)
	_, paraEstrutura := para.Underlying().(*types.Struct)
	_, deEstrutura := de.Underlying().(*types.Struct)
	if paraEstrutura || deEstrutura {
		l.abrir(para)
		l.abrir(de)
	}
}

// Quem recebe `t` pode compará-lo e ler o que se vê de fora do pacote dele.
func (l *leitor) abrir(t types.Type) {
	l.comparar(t)
	l.expor(t)
}

// Comparar dois valores lê tudo o que há neles; dois ponteiros, não.
func (l *leitor) comparar(t types.Type) {
	if t == nil || l.comparados[t] {
		return
	}
	switch u := t.Underlying().(type) {
	case *types.Array:
		l.comparar(u.Elem())
	case *types.Struct:
		l.comparados[types.Unalias(t)] = true
		for i := range u.NumFields() {
			l.comparar(u.Field(i).Type())
		}
	}
}

// Marca `t` e tudo o que se alcança a partir dele.
func (l *leitor) expor(t types.Type) {
	if t == nil || l.expostos[t] {
		return
	}
	switch t := types.Unalias(t).(type) {
	case *types.Named:
		l.expostos[t] = true
		for i := range t.TypeArgs().Len() {
			l.expor(t.TypeArgs().At(i))
		}
		l.expor(t.Underlying())
	case *types.Pointer:
		l.expor(t.Elem())
	case *types.Slice:
		l.expor(t.Elem())
	case *types.Array:
		l.expor(t.Elem())
	case *types.Chan:
		l.expor(t.Elem())
	case *types.Map:
		l.expor(t.Key())
		l.expor(t.Elem())
	case *types.Struct:
		l.expostos[t] = true
		for i := range t.NumFields() {
			l.expor(t.Field(i).Type())
		}
	}
}

func nomeados(tipos map[types.Type]bool) []string {
	nomes := map[string]bool{}
	for t := range tipos {
		if n, ok := t.(*types.Named); ok && n.Obj().Pkg() != nil {
			nomes[caminho(n.Obj().Pkg().Path())+"."+n.Obj().Name()] = true
		}
	}
	return chaves(nomes)
}

// Quem é o objeto: o mesmo em todo pacote. Vazio, o que não está fora de tudo nem é um campo. No método, também o tipo dele.
func (l *leitor) chaveDe(objeto types.Object) (chave, tipo string) {
	if objeto == nil || objeto.Pkg() == nil {
		return "", ""
	}
	if campo, ok := objeto.(*types.Var); ok && campo.IsField() {
		return l.chaveDoCampo(campo), ""
	}
	pacote := caminho(objeto.Pkg().Path())
	if f, ok := objeto.(*types.Func); ok {
		f = f.Origin()
		if recebe := f.Type().(*types.Signature).Recv(); recebe != nil {
			t := types.Unalias(recebe.Type())
			if p, ok := t.(*types.Pointer); ok {
				t = types.Unalias(p.Elem())
			}
			if n, ok := t.(*types.Named); ok && !types.IsInterface(n) {
				return pacote + "." + n.Obj().Name() + "." + f.Name(), n.Obj().Name()
			}
			return "", ""
		}
	}
	if objeto.Parent() != objeto.Pkg().Scope() {
		return "", ""
	}
	return pacote + "." + objeto.Name(), ""
}

// O campo é o do lugar em que está escrito, seja qual for o tipo pelo qual se chega a ele.
func (l *leitor) chaveDoCampo(campo *types.Var) string {
	onde := l.fset.Position(campo.Pos())
	return fmt.Sprintf("%s/%s:%d.%s", caminho(campo.Pkg().Path()), filepath.Base(onde.Filename), onde.Line, campo.Name())
}
