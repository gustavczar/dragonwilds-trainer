<p align="center">
  <img src="assets/banner.svg" alt="Dragonwilds Trainer: um painel no jogo com dezenas de funções para RuneScape: Dragonwilds" width="100%">
</p>

<p align="center">
  <a href="README.md">English</a> · <b>Português (Brasil)</b>
</p>

<p align="center">
  <a href="https://github.com/gustavczar/dragonwilds-trainer/releases/latest"><img alt="Última versão" src="https://img.shields.io/github/v/release/gustavczar/dragonwilds-trainer?color=e0782f"></a>
  <a href="https://github.com/gustavczar/dragonwilds-trainer/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/gustavczar/dragonwilds-trainer/ci.yml?branch=main&label=ci"></a>
  <img alt="Plataforma" src="https://img.shields.io/badge/plataforma-Windows%20x64-3f7d5a">
  <img alt="Licença" src="https://img.shields.io/badge/licen%C3%A7a-MIT%20ou%20Apache--2.0-blue">
</p>

Um trainer open source para **RuneScape: Dragonwilds**, escrito em Rust. Você
coloca um arquivo na pasta do jogo, aperta `Esc` dentro do jogo e liga ou desliga
as funções num painel pequeno. Sem launcher, sem instalador, nada rodando fora do jogo.

> [!WARNING]
> **Mundo compartilhado é por sua conta.** As
> [diretrizes de modding da Jagex](https://legal.jagex.com/docs/policies/runescape-dragonwilds-community-modding-guidelines)
> permitem cheats no single player e proíbem no jogo compartilhado. O trainer não
> se desliga quando outras pessoas entram: o painel mostra um aviso e as funções
> continuam. Use num mundo compartilhado só se todo mundo ali concordar, e aceite
> o risco para a sua conta. Algumas funções podem não valer num mundo hospedado
> por outra pessoa.

## Funções

| Função | Padrão | O que faz |
| --- | :---: | --- |
| Runas grátis | ligada | Mantém a bolsa de runas cheia: as magias nunca ficam sem runa. |
| Sem cooldown | ligada | As magias ficam prontas logo depois de usadas. |
| Slots cheios | ligada | Mantém a última fileira da mochila e o primeiro slot de munição no máximo de cada item (50, 99, 999 ou 9999). |
| Vida infinita | desligada | Mantém a barra de vida cheia; você não morre. |
| Stamina infinita | ligada | Mantém a stamina cheia. |
| Barra azul infinita | ligada | Mantém cheia a barra azul embaixo da vida, usada pelas habilidades especiais. |
| One Hit | desligada | Qualquer inimigo que você acertar, com qualquer arma ou magia, morre logo em seguida e solta os itens normalmente. |
| Dano x10 | desligada | Cada golpe seu, com qualquer arma ou magia, causa dez vezes o dano; os inimigos mortos soltam os itens normalmente. Com o One Hit ligado, vale o One Hit. Árvores e minérios também recebem o dano. |
| Peso zero | ligada | Os itens carregados não pesam nada. |
| Construção livre | desligada | As peças de construção que você já desbloqueou não gastam material. O que não foi desbloqueado continua bloqueado. Num mundo hospedado por outra pessoa, pode não valer. |
| Craft livre | desligada | As receitas que você já desbloqueou, em qualquer bancada ou estação, não gastam material; a fornalha funde sem minério. O que não foi desbloqueado continua bloqueado. Num mundo hospedado por outra pessoa, pode não valer. |
| Craft instantâneo | desligada | O craft e o processamento nas estações terminam quase na hora. *(em teste)* |
| Craft rende 10x | desligada | Cada craft rende dez vezes mais. *(em teste)* |
| Sem fome, sede ou cansaço | desligada | Sustento, hidratação e resistência sempre cheios. |
| Sem desgaste de equipamento | desligada | Equipamento e ferramentas não se desgastam. |
| Velocidade x2 | desligada | Andar e correr duas vezes mais rápido. |
| Sem dano de queda | desligada | Pular de qualquer altura sem perder vida. *(em teste)* |
| Voar | desligada | Espaço sobe, Ctrl desce. *(em teste)* |
| Atravessar paredes | desligada | Só funciona junto com o voo. *(em teste)* |
| Pulo alto | desligada | Pulos chegam a cerca do dobro da altura. *(em teste)* |
| Teleporte grátis nas lodestones | desligada | Lodestones e tocas não cobram. *(em teste)* |
| XP x5 | desligada | Todo ganho de XP conta cinco vezes. *(em teste)* |
| Mais perks ativos | desligada | Aumenta quantos perks ficam ativos ao mesmo tempo. *(em teste)* |
| Sem spawn de monstros | desligada | O jogo para de criar monstros novos; ao desligar, o spawn volta como estava. *(em teste)* |
| Zonas sem monstros | desligada | Monstro que entra numa das suas zonas some. As zonas são criadas na vista **Spawn**. *(em teste)* |

### Boosts

Funções extras que aumentam um valor do próprio jogo enquanto estão ligadas e devolvem o original quando você desliga:
sempre crítico, ataques mais rápidos, flechas voltam, imune a efeitos, furtividade, arqueiros inimigos sempre erram,
mineração e lenhador rápidos, mais minério e madeira, coleta sempre crítica, achados raros na madeira, ferramentas
de coleta x3, ímã de itens longo, coletar tudo de longe, radar de minério amplo, pesca perfeita, chef perfeito, craft
com sorte, buffs longos, nunca sente frio, montaria rápida, controle total no ar, reparo de construção grátis, baús
ligados de longe, estações sem acabar combustível (fica salvo no mundo) e plantação sem doença.

As funções marcadas **em teste** no painel ainda não foram testadas a fundo no jogo, e os valores podem mudar.

### O painel

Aperte `Esc` e clique em **DW**. A barra lateral agrupa as funções por categoria, com a vista **Ligadas** e uma
busca (`Ctrl+F`, acento opcional). Cada função pode ganhar um **atalho de teclado**, que funciona com o painel fechado
enquanto o jogo está em foco. Os **perfis** guardam um conjunto de funções e ligam todas num clique.

As escolhas ficam salvas em `dw-trainer/settings.json` e voltam na próxima vez que você jogar.
O painel abre em português quando o Windows está em português, e dá para trocar o idioma nele.

## Itens, desbloqueios e ações no mundo

Em **Itens**, busque na lista (nomes no idioma do jogo), selecione um item e escolha quantos quer adicionar à mochila.

As ações de um clique liberam todas as montarias, receitas, peças de construção, feitiços, santuários de vida e
entradas do diário, levam todas as habilidades e a reputação com todos os vendedores ao máximo, ativam todas as tocas
de kebbit, revelam o mapa, teleportam para o marcador do mapa, fazem a plantação crescer, entregam um kit de
equipamento (tier 1 a 8) e ligam ou desligam o modo foto e a barra de vida dos inimigos. Os desbloqueios são
permanentes: o trainer faz um backup do save em `dw-trainer\backups\` antes do primeiro de cada sessão, e só
desbloqueia o que o jogo consegue carregar de volta do save.

Problema conhecido: o **Tempo limpo** ainda não muda o clima.

## Spawn

*(em teste)* Em **Spawn**, escolha uma criatura na lista (com busca), a quantidade (1 a 10) e o nível (1 a 10):
ela aparece alguns metros à sua frente. A lista só mostra criaturas que o jogo já carregou perto de você, então
ela enche conforme você explora. **Remover monstros perto** tira todos os monstros no raio escolhido (5 a 200 m),
sem loot. **Criar zona aqui** salva a sua posição e um raio como zona sem monstros; com a função
**Zonas sem monstros** ligada, monstro que entra na zona some. As zonas ficam no `settings.json`, não no save.
Montarias, NPCs, vendedores, companheiros e pets nunca são removidos.

## Instalação

1. Baixe o `version.dll` da [versão mais recente](https://github.com/gustavczar/dragonwilds-trainer/releases/latest).
2. Abra a pasta do jogo (Steam: botão direito no jogo → **Gerenciar** → **Procurar arquivos locais**)
   e coloque o arquivo em `RSDragonwilds\Binaries\Win64\`.
3. Abra o jogo como sempre. Um cartão no canto superior direito mostra o trainer
   carregando, passo a passo, e diz **Pronto** quando termina (em geral menos de
   um minuto; numa abertura lenta ele espera até 20 minutos).
4. Carregue o seu mundo e aperte `Esc`. Clique no ícone **DW** no canto superior
   direito para abrir o painel.

Para desinstalar, apague o `version.dll` e a pasta `dw-trainer` ao lado dele.

> [!TIP]
> Faça backup do save antes. O trainer muda o seu personagem e o inventário, e o
> jogo salva essas mudanças como qualquer outra.

### Conferir o download

Toda versão é compilada a partir do código da tag pelo GitHub Actions, nunca num
computador pessoal. O `SHA256SUMS.txt` vem junto com a DLL, e com o
[GitHub CLI](https://cli.github.com/) dá para conferir de onde o arquivo veio:

```sh
gh attestation verify version.dll -R gustavczar/dragonwilds-trainer
```

## Perguntas frequentes

<details>
<summary><b>O ícone não aparece quando aperto Esc.</b></summary>

O painel é desenhado sobre o DirectX 12, o renderizador padrão do jogo. Se você
colocou `-dx11` nas opções de inicialização, tire. Sem o painel, as funções
continuam rodando com as escolhas salvas. O `dw-trainer/trainer.log` deve terminar
com `trainer ready: press Esc in game`.
</details>

<details>
<summary><b>O antivírus acusou a DLL.</b></summary>

Trainers funcionam entrando no jogo e interceptando uma função dele, que é
justamente o que algumas heurísticas de antivírus procuram. O código está todo
aqui, o binário é compilado pelo GitHub Actions, e dá para conferir como mostrado
acima, ou [compilar você mesmo](#compilar).
</details>

<details>
<summary><b>Uma atualização do jogo vai quebrar o trainer?</b></summary>

Provavelmente não. O trainer acha cada função e campo do jogo **pelo nome**, pelos
dados de reflexão da Unreal Engine, toda vez que o jogo abre, em vez de usar
endereços fixos de memória. Se algo quebrar, o `trainer.log` diz o que não foi
encontrado. Abra uma issue com esse arquivo.
</details>

<details>
<summary><b>Posso ser banido?</b></summary>

As diretrizes de modding da Jagex permitem cheats no single player e proíbem no
jogo compartilhado, e o trainer não impede o uso ali. No single player você segue
as diretrizes; num mundo compartilhado, não. De todo jeito, ninguém pode garantir
nada sobre um jogo que não controla. Use por sua conta e risco.
</details>

<details>
<summary><b>Steam Deck / Linux?</b></summary>

Não testado. No Proton, as opções de inicialização
`WINEDLLOVERRIDES="version=n,b" %command%` devem carregá-lo. Relatos são bem-vindos.
</details>

<details>
<summary><b>O que mais eu preciso saber?</b></summary>

- O jogo tem um relatório de crash. Se o jogo travar com o trainer carregado, o
  relatório enviado ao desenvolvedor lista a DLL do trainer.
- Com um arquivo vazio chamado `READONLY` dentro de `dw-trainer/`, o trainer só lê
  o jogo e grava no log o que encontrou, sem mudar nada.
- Testado com o jogo na versão 1.0.2.2 (build Steam 26658295, Unreal Engine 5.6.1) no Windows 11.
</details>

## Como funciona

```mermaid
flowchart LR
    G[O jogo abre] -->|carrega da própria pasta| P[proxy version.dll]
    P -->|repassa cada export| S[version.dll do System32]
    P --> R[Lê a reflexão da UE:<br>classes, campos e funções pelo nome]
    R --> H[Intercepta UObject::ProcessEvent]
    H -->|4x por segundo, na thread do jogo| F[Aplica as funções ligadas]
    H --> U[Painel do Esc<br>hudhook + Dear ImGui]
```

| Crate | Papel |
| --- | --- |
| `dw-core` | Independente de plataforma: o leitor da reflexão da Unreal Engine 5.6 e as regras de cada função. Testado sem o jogo. |
| `dw-win` | O `version.dll` que o jogo carrega: acha a engine, intercepta o `UObject::ProcessEvent` para ter um tick na thread do jogo, aplica as funções e desenha o painel com o [hudhook](https://github.com/veeenu/hudhook). |
| `dw-probe` | Ferramenta de desenvolvimento: inspeciona o jogo rodando, de fora e só lendo. |

## Compilar

Precisa do [Rust](https://rustup.rs/) (stable) e das ferramentas de build do MSVC no Windows.

```sh
cargo test --workspace
cargo build -p dw-win --release   # -> target/release/version.dll
```

## Contribuir

Issues e pull requests são bem-vindos. Para reportar um bug, anexe o
`dw-trainer/trainer.log` e diga qual versão do jogo você usa.

## Licença e créditos

Licenciado, à sua escolha, pela [Apache License 2.0](LICENSE-APACHE) ou pela
[licença MIT](LICENSE-MIT). Gratuito, sem funções pagas.

<sub>Created using intellectual property belonging to Jagex Limited under the terms of Jagex's Fan Content Policy. This content is not endorsed by or affiliated with Jagex. RuneScape e Dragonwilds são marcas da Jagex Limited.</sub>
