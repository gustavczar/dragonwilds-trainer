**Shared worlds are your responsibility.** Jagex's modding guidelines allow cheats in single player only. The trainer keeps running when others join and the panel warns; use it there only when everyone agrees.

### Install
1. Download `version.dll` below.
2. Put it in `RSDragonwilds\Binaries\Win64\` inside the game folder (Steam: right-click the game → Manage → Browse local files).
3. Start the game. A card in the top-right corner shows the trainer loading and says **Ready** when it is done.
4. Load your world and press `Esc`: click the **DW** icon in the top-right corner.

### New in this version
- **Spawn view** *(testing)*: spawn any creature the game has loaded around you (1 to 10 at a time, level 1 to 10), and remove every monster within a radius you choose (5 to 200 m).
- **No monster spawns** *(testing)*: the game stops spawning new wild monsters; turning it off puts spawning back as it was.
- **Monster-free zones** *(testing)*: save your position and a radius as a zone; monsters that walk into it disappear. Zones live in `dw-trainer\settings.json`, not in your save. Mounts, NPCs, vendors, companions and pets are never removed.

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
- **Vista Spawn** *(em teste)*: crie qualquer criatura que o jogo já carregou perto de você (1 a 10 por vez, nível 1 a 10) e remova todos os monstros num raio que você escolhe (5 a 200 m).
- **Sem spawn de monstros** *(em teste)*: o jogo para de criar monstros novos; ao desligar, o spawn volta como estava.
- **Zonas sem monstros** *(em teste)*: salve a sua posição e um raio como zona; monstro que entra nela some. As zonas ficam no `dw-trainer\settings.json`, não no save. Montarias, NPCs, vendedores, companheiros e pets nunca são removidos.

As funções marcadas **em teste** no painel ainda não foram testadas a fundo no jogo. Problema conhecido: o **Tempo limpo** ainda não muda o clima.

Para desinstalar, apague o `version.dll` e a pasta `dw-trainer` ao lado dele.

_Created using intellectual property belonging to Jagex Limited under the terms of Jagex's Fan Content Policy. This content is not endorsed by or affiliated with Jagex._
