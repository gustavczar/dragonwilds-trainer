**Shared worlds are your responsibility.** Jagex's modding guidelines allow cheats in single player only. The trainer keeps running when others join and the panel warns; use it there only when everyone agrees.

### Install
1. Download `version.dll` below.
2. Put it in `RSDragonwilds\Binaries\Win64\` inside the game folder (Steam: right-click the game → Manage → Browse local files).
3. Start the game. A card in the top-right corner shows the trainer loading and says **Ready** when it is done.
4. Load your world and press `Esc`: click the **DW** icon in the top-right corner.

### New in this version
- **New panel**: switches grouped by category, an **On now** view, search (`Ctrl+F`), **profiles** and per-switch **hotkeys** that work with the panel closed.
- **25 boosts**: always critical, faster attacks, fast mount, full air control, perfect fishing, master chef, extra ore and logs and more. They raise the game's own values and put them back when turned off.
- **New switches**: move speed x2, fly, walk through walls, high jump, no fall damage, free lodestone teleports, XP x5, more active perks, no hunger, no durability loss, instant crafting and crafting yield x10.
- **Items and unlocks**: add any item (names in the game's language); unlock mounts, recipes, building pieces, spells, health shrines and journal entries; max skills and vendor reputation; activate kebbit burrows, reveal the map, teleport to the map waypoint, grow crops, gear kit (tier 1 to 8), photo mode and enemy health bars. The save is backed up to `dw-trainer\backups\` before the first unlock in each session, and only what the game can load back is unlocked.
- **Fixed**: with free crafting already on, a world could hang on the loading screen (stations resumed their saved work with the edited recipes). Recipe switches now wait until you are in the world.

Switches marked **testing** in the panel have not been fully tested in game yet. Known issue: **Clear weather** does not change the weather yet.

To uninstall, delete `version.dll` and the `dw-trainer` folder next to it.
`SHA256SUMS.txt` holds the file's checksum; `gh attestation verify version.dll -R gustavczar/dragonwilds-trainer` proves it was built from this tag by GitHub Actions.

---

**Mundo compartilhado é por sua conta.** As diretrizes de modding da Jagex permitem cheats só no single player. O trainer continua ligado quando outras pessoas entram e o painel avisa; use ali só se todo mundo concordar.

### Instalação
1. Baixe o `version.dll` abaixo.
2. Coloque em `RSDragonwilds\Binaries\Win64\` dentro da pasta do jogo (Steam: botão direito no jogo → Gerenciar → Procurar arquivos locais).
3. Abra o jogo. Um cartão no canto superior direito mostra o trainer carregando e diz **Pronto** quando termina.
4. Carregue o seu mundo e aperte `Esc`: clique no ícone **DW** no canto superior direito.

### Novidades desta versão
- **Painel novo**: funções agrupadas por categoria, vista **Ligadas**, busca (`Ctrl+F`), **perfis** e **atalhos de teclado** por função que funcionam com o painel fechado.
- **25 boosts**: sempre crítico, ataques mais rápidos, montaria rápida, controle total no ar, pesca perfeita, chef perfeito, mais minério e madeira e outros. Eles aumentam valores do próprio jogo e devolvem o original quando você desliga.
- **Funções novas**: velocidade x2, voar, atravessar paredes, pulo alto, sem dano de queda, teleporte grátis nas lodestones, XP x5, mais perks ativos, sem fome, sem desgaste, craft instantâneo e craft rende 10x.
- **Itens e desbloqueios**: adicione qualquer item (nomes no idioma do jogo); libere montarias, receitas, peças de construção, feitiços, santuários de vida e entradas do diário; habilidades e reputação no máximo; tocas de kebbit, mapa revelado, teleporte para o marcador, plantação crescida, kit de equipamento (tier 1 a 8), modo foto e barra de vida dos inimigos. O save ganha um backup em `dw-trainer\backups\` antes do primeiro desbloqueio de cada sessão, e só é liberado o que o jogo consegue carregar de volta.
- **Corrigido**: com o craft livre já ligado, o mundo podia travar na tela de carregamento (as estações retomavam o trabalho salvo com as receitas alteradas). Agora as funções de receita esperam você entrar no mundo.

As funções marcadas **em teste** no painel ainda não foram testadas a fundo no jogo. Problema conhecido: o **Tempo limpo** ainda não muda o clima.

Para desinstalar, apague o `version.dll` e a pasta `dw-trainer` ao lado dele.

_Created using intellectual property belonging to Jagex Limited under the terms of Jagex's Fan Content Policy. This content is not endorsed by or affiliated with Jagex._
