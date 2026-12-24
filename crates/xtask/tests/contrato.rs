//! O contrato da Saúde com quem a usa: o mesmo alcance em toda linguagem. O projeto daqui é um só, escrito em cada uma, e o que
//! se espera dele também. Se uma linguagem recebe menos, o erro é do motor: a que não cumpre tudo não entra.
//!
//! Na dúvida sobre um item, o motor o cala. O que ele não pode é deixar de olhar um tipo de item.
mod projeto;

use projeto::Projeto;
use std::collections::BTreeSet;

const NINGUEM_USA: &str = "ninguém usa";

/// A etapa, o nome e o motivo. Os nomes vão em minúsculas: em Go, a maiúscula diz quem pode usar.
const CONTRATO: [(&str, &str, &str); 12] = [
    // A função que ninguém chama, e a que só ela chama.
    ("APAGAR", "morta", NINGUEM_USA),
    ("APAGAR", "ajudante", "só o que também é para apagar usa"),
    // A que só existe para o teste dela.
    ("APAGAR", "provada", "só os testes dela usam, apague junto"),
    // A que tem o nome de outra, que é usada.
    ("APAGAR", "ler", NINGUEM_USA),
    ("APAGAR", "conta.zerar", NINGUEM_USA),
    ("APAGAR", "conta.velho", "preenchido e nunca lido"),
    ("APAGAR", "esquecido", NINGUEM_USA),
    ("APAGAR", "limite", NINGUEM_USA),
    // O arquivo inteiro, sem repetir o que há nele.
    ("APAGAR", "sozinho", "ninguém importa"),
    ("JUNTAR", "dobrar ×2", ""),
    ("SIMPLIFICAR", "densa", ""),
    // A troca é de cada linguagem; haver uma é de todas.
    ("POLIR", "uma troca", ""),
];

/// Confere o projeto com o contrato. O que não pode aparecer, por ser usado de um jeito que não se vê: `area`, que uma interface
/// pede; `doutro`, que só se usa onde o compilador não olha; `preparar`, de um teste que prova o que fica; e `gerada`.
fn cumpre(projeto: &Projeto) {
    let target = projeto.0.join("target");
    let mut achados = BTreeSet::new();
    for etapa in ["APAGAR", "JUNTAR", "SIMPLIFICAR", "POLIR"] {
        for linha in projeto.lista(etapa, &target) {
            let partes: Vec<&str> = linha.split(" · ").collect();
            let nome = partes[0].replace("::", ".").to_lowercase();
            achados.insert(match etapa {
                "APAGAR" => (etapa, sem_extensao(&nome), partes.last().unwrap().to_string()),
                "POLIR" => (etapa, "uma troca".to_string(), String::new()),
                _ => (etapa, nome, String::new()),
            });
        }
    }
    let contrato: BTreeSet<_> = CONTRATO.into_iter().map(|(etapa, nome, nota)| (etapa, nome.to_string(), nota.to_string())).collect();
    let falta: Vec<_> = contrato.difference(&achados).collect();
    let sobra: Vec<_> = achados.difference(&contrato).collect();
    assert!(falta.is_empty() && sobra.is_empty(), "\nfalta: {falta:#?}\nsobra: {sobra:#?}");
}

fn sem_extensao(nome: &str) -> String {
    [".rs", ".ts", ".go"].iter().find_map(|fim| nome.strip_suffix(fim)).unwrap_or(nome).to_string()
}

/// Uma função que decide demais: `se` é um `if` da linguagem, com `N` no lugar do número.
fn densa(comeco: &str, se: &str, fim: &str) -> String {
    let decisoes: String = (0..16).map(|i| se.replace('N', &i.to_string())).collect();
    format!("{comeco}{decisoes}{fim}")
}

#[test]
fn rust_cumpre_o_contrato() {
    let principal = r#"mod contas;
mod formas;
mod gerado;

fn main() {
    let conta = contas::Conta::nova(2);
    println!("{} {} {}", contas::ler(&conta), formas::total(), densa(3));
    println!("{} {}", dobrar(&[1, 2]), duplicar(&[3]));
    for i in vec![1, 2] {
        println!("{i}");
    }
    #[cfg(target_os = "linux")]
    doutro();
}

fn morta() -> u32 {
    ajudante()
}

fn ajudante() -> u32 {
    5
}

const LIMITE: u32 = 3;

fn doutro() {}

fn dobrar(numeros: &[u32]) -> u32 {
    let total: u32 = numeros.iter().map(|n| n * 2).sum();
    if total > 100 { 100 } else { total }
}

fn duplicar(numeros: &[u32]) -> u32 {
    let total: u32 = numeros.iter().map(|n| n * 2).sum();
    if total > 100 { 100 } else { total }
}
"#;
    let contas = r#"pub struct Conta {
    total: u32,
    velho: u32,
}

impl Conta {
    pub fn nova(total: u32) -> Conta {
        Conta { total, velho: 1 }
    }

    pub fn zerar(&mut self) {
        self.total = 0;
    }
}

pub fn ler(conta: &Conta) -> u32 {
    conta.total
}

pub fn provada() -> u32 {
    7
}

pub fn preparar() -> Conta {
    Conta::nova(4)
}

pub struct Esquecido {
    pub lado: u32,
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_dela() {
        assert_eq!(provada(), 7);
    }

    #[test]
    fn de_quem_fica() {
        assert_eq!(ler(&preparar()), 4);
    }
}
"#;
    let formas = r#"pub trait Forma {
    fn area(&self) -> u32;
}

pub struct Quadrado {
    lado: u32,
}

impl Forma for Quadrado {
    fn area(&self) -> u32 {
        self.lado * self.lado
    }
}

pub fn total() -> u32 {
    let forma: Box<dyn Forma> = Box::new(Quadrado { lado: 2 });
    forma.area()
}

pub fn ler() -> u32 {
    1
}
"#;
    let densa = densa("\nfn densa(x: u32) -> u32 {\n    let mut y = x;\n", "    if x > N {\n        y += N;\n    }\n", "    y\n}\n");
    cumpre(&Projeto::novo(
        "contrato-rust",
        &[
            ("src/main.rs", &(principal.to_string() + &densa)),
            ("src/contas.rs", contas),
            ("src/formas.rs", formas),
            ("src/gerado.rs", "// @generated\npub fn gerada() {}\n"),
            ("src/sozinho.rs", "pub fn isolada() -> u32 {\n    1\n}\n"),
        ],
    ));
}

#[test]
fn typescript_cumpre_o_contrato() {
    let principal = r#"import { Conta, ler } from './contas';
import { total } from './formas';
import './gerado';

const conta = new Conta(2);
console.log(ler(conta), total(), densa(3), dobrar([1, 2]), duplicar([3]));
console.log([1, 2].filter((n) => n > 1)[0]);

function morta(): number {
  return ajudante();
}

function ajudante(): number {
  return 5;
}

const LIMITE = 3;

function doutro(): void {}

function dobrar(numeros: number[]): number {
  const total = numeros.map((n) => n * 2).reduce((a, b) => a + b, 0);
  return total > 100 ? 100 : total;
}

function duplicar(numeros: number[]): number {
  const total = numeros.map((n) => n * 2).reduce((a, b) => a + b, 0);
  return total > 100 ? 100 : total;
}
"#;
    let contas = r#"export class Conta {
  total: number;
  private velho: number;

  constructor(total: number) {
    this.total = total;
    this.velho = 1;
  }

  zerar(): void {
    this.total = 0;
  }
}

export function ler(conta: Conta): number {
  return conta.total;
}

export function provada(): number {
  return 7;
}

export function preparar(): Conta {
  return new Conta(4);
}

export interface Esquecido {
  lado: number;
}
"#;
    let formas = r#"export interface Forma {
  area(): number;
}

class Quadrado {
  lado = 2;

  area(): number {
    return this.lado * this.lado;
  }
}

export function total(): number {
  const forma: Forma = new Quadrado();
  return forma.area();
}

export function ler(): number {
  return 1;
}
"#;
    let testes = r#"import { ler, preparar, provada } from './contas';

test('só dela', () => {
  expect(provada()).toBe(7);
});

test('de quem fica', () => {
  expect(ler(preparar())).toBe(4);
});
"#;
    let densa = densa("\nfunction densa(x: number): number {\n  let y = x;\n", "  if (x > N) {\n    y += N;\n  }\n", "  return y;\n}\n");
    cumpre(&Projeto::sem_manifesto(
        "contrato-ts",
        &[
            ("package.json", r#"{"name": "prova", "version": "0.0.0", "private": true, "main": "src/main.ts"}"#),
            ("index.html", "<button onclick=\"doutro()\">x</button>\n"),
            ("src/main.ts", &(principal.to_string() + &densa)),
            ("src/contas.ts", contas),
            ("src/contas.test.ts", testes),
            ("src/formas.ts", formas),
            ("src/gerado.ts", "// @generated\nexport function gerada(): void {}\n"),
            ("src/sozinho.ts", "export function isolada(): number {\n  return 1;\n}\n"),
        ],
    ));
}

#[test]
fn go_cumpre_o_contrato() {
    let principal = r#"package main

import (
	"fmt"

	"prova/contas"
	"prova/formas"
)

func main() {
	conta := contas.Nova(2)
	fmt.Println(contas.Ler(conta), formas.Total(), densa(3), dobrar([]int{1, 2}), duplicar([]int{3}))
	tudo := ""
	for _, nome := range []string{"a", "b"} {
		tudo += nome
	}
	fmt.Println(tudo)
}

func morta() int { return ajudante() }

func ajudante() int { return 5 }

const limite = 3

func doutro() {}

func dobrar(numeros []int) int {
	total := 0
	for _, n := range numeros {
		total += n * 2
	}
	return min(total, 100)
}

func duplicar(numeros []int) int {
	total := 0
	for _, n := range numeros {
		total += n * 2
	}
	return min(total, 100)
}
"#;
    let contas = r#"package contas

type Conta struct {
	total int
	velho int
}

func Nova(total int) *Conta { return &Conta{total: total, velho: 1} }

func (c *Conta) zerar() { c.total = 0 }

func Ler(conta *Conta) int { return conta.total }

func Provada() int { return 7 }

func Preparar() *Conta { return Nova(4) }

type Esquecido struct{ Lado int }
"#;
    let formas = r#"package formas

type Forma interface{ Area() int }

type quadrado struct{ lado int }

func (q quadrado) Area() int { return q.lado * q.lado }

func Total() int {
	var forma Forma = quadrado{lado: 2}
	return forma.Area()
}

func Ler() int { return 1 }
"#;
    let testes = r#"package contas

import "testing"

func TestSoDela(t *testing.T) {
	if Provada() != 7 {
		t.Fatal()
	}
}

func TestDeQuemFica(t *testing.T) {
	if Ler(Preparar()) != 4 {
		t.Fatal()
	}
}
"#;
    let densa = densa("\nfunc densa(x int) int {\n\ty := x\n", "\tif x > N {\n\t\ty += N\n\t}\n", "\treturn y\n}\n");
    cumpre(&Projeto::sem_manifesto(
        "contrato-go",
        &[
            ("go.mod", "module prova\n\ngo 1.22\n"),
            ("main.go", &(principal.to_string() + &densa)),
            ("so_linux.go", "package main\n\nfunc init() { doutro() }\n"),
            ("contas/contas.go", contas),
            ("contas/contas_test.go", testes),
            ("formas/formas.go", formas),
            ("gerado.go", "// Code generated por algo. DO NOT EDIT.\n\npackage main\n\nfunc gerada() {}\n"),
            ("sozinho/sozinho.go", "package sozinho\n\nfunc Isolada() int { return 1 }\n"),
        ],
    ));
}
