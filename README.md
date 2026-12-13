# Samsung Linux Control

Aplicativo em desenvolvimento para controlar recursos disponíveis em notebooks
Samsung Galaxy Book com Linux. O objetivo inicial é o Pop!_OS 26.04 com COSMIC;
compatibilidade com GNOME e KDE será considerada depois.

O projeto também é um exercício de aprendizado: as decisões e mudanças devem ser
explicadas em etapas pequenas, com a documentação atualizada conforme o trabalho
avança.

## Objetivos iniciais

- Detectar recursos pelo que o kernel e o firmware realmente expõem, sem assumir
  que todos os modelos Galaxy Book têm os mesmos controles.
- Oferecer os quatro perfis de desempenho quando estiverem disponíveis, em vez
  de reduzir a escolha a três modos.
- Permitir configurar o limite de carga entre 80% e 95%, se o notebook aceitar
  essa configuração.
- Permitir ligar o notebook ao abrir a tampa, se o firmware oferecer essa opção.
- Priorizar um applet integrado ao painel do COSMIC.
- Planejar a distribuição Flatpak sem executar a interface como root nem
  contornar o sandbox.

## Recursos e interfaces do kernel

O driver upstream `samsung-galaxybook` dá suporte a uma lista de identificadores
ACPI, incluindo `SAM0430`. O suporte efetivo a cada recurso depende do modelo e
do firmware:

- **Perfis de desempenho:** `platform_profile_choices` informa as opções
  disponíveis e `platform_profile` informa o perfil atual. O driver Samsung
  mapeia os modos de firmware para os valores padronizados do kernel:
  `low-power`, `quiet`, `balanced` e `performance`. A aplicação deve apresentar
  as escolhas anunciadas pelo sistema, não presumir que todas estarão
  disponíveis.
- **Limite de carga:** o atributo padronizado
  `/sys/class/power_supply/BAT*/charge_control_end_threshold` permite consultar
  o limite da bateria quando o driver e o hardware o suportam. A interface do
  aplicativo deverá oferecer valores entre 80% e 95%, além de uma forma clara de
  desativar o limite. A presença do atributo precisa ser confirmada; a leitura
  de um valor, sozinha, não prova que o recurso funciona como esperado no
  hardware.
- **Ligar ao abrir a tampa:** quando disponível, o atributo de firmware
  `power_on_lid_open` permite consultar e alterar essa opção por meio de
  `current_value` (0 = desligado, 1 = ligado). O popup só mostra o controle
  quando o firmware expõe esse atributo.
- **Bloqueio de câmera e microfone:** quando disponível, o atributo
  `block_recording` usa os mesmos valores booleanos em `current_value`. O driver
  também emite o estado do obturador de privacidade para o sistema.
- **Carregamento USB:** o atributo `usb_charging` pode controlar a alimentação
  das portas USB em estados de baixo consumo, mas só deve ser mostrado se o
  firmware o anunciar. O applet usa `current_value` e as opções informadas pelo
  firmware para apresentar e validar o interruptor.

Referências:

- [Documentação do driver Samsung Galaxy Book no kernel](https://github.com/torvalds/linux/blob/master/Documentation/admin-guide/laptops/samsung-galaxybook.rst)
- [Código do driver Samsung Galaxy Book no kernel](https://github.com/torvalds/linux/blob/master/drivers/platform/x86/samsung-galaxybook.c)
- [Documentação da interface platform profile](https://docs.kernel.org/userspace-api/sysfs-platform_profile.html)

## Estado atual

`src/main.rs` inicia o applet COSMIC: o botão no painel abre um popup que consulta
o perfil de energia atual, as opções anunciadas pelo kernel e o limite de carga
detectado. O ícone reflete o perfil conhecido e o estado é atualizado a cada
dois segundos.

O popup permite selecionar um perfil de energia entre as opções anunciadas pelo
kernel. A troca pede autorização pelo PolicyKit, é confirmada pelo serviço de
sistema e atualiza o ícone do painel. Para cada bateria compatível, o popup
mostra o limite atual e o controle de ativar/desativar junto ao rótulo
**Limite de carregamento**. O slider de 80% a 95% fica na linha abaixo, com o
percentual selecionado visível ao lado. O nome da bateria aparece numa dica ao
passar o mouse sobre o limite atual. Quando o limite está desligado, o slider
fica esmaecido e não aceita alterações. A seleção só é enviada depois de
pressionar **Aplicar**. O applet permanece sem privilégios e não escreve
diretamente em `sysfs`.

Quando o firmware oferece `power_on_lid_open`, o popup também mostra um
interruptor para ligar o notebook ao abrir a tampa. A alteração é autorizada
pelo PolicyKit e confirmada pelo serviço D-Bus no host.

Quando o firmware oferece `block_recording`, o popup também mostra um
interruptor para bloquear ou permitir o acesso à câmera e ao microfone. O
estado é atualizado pelo applet e a alteração é confirmada pelo serviço D-Bus.

Quando disponível, `usb_charging` aparece como um interruptor separado para
manter as portas USB alimentadas durante estados de baixo consumo ou com o
notebook desligado. Esse controle não é exposto no Galaxy Book usado para
desenvolver o applet.

Quando o LED `samsung-galaxybook::kbd_backlight` está disponível, o popup
mostra o nível da luz do teclado e permite escolher a intensidade anunciada
pelo driver. O valor só é escrito ao pressionar **Aplicar**. Esse LED não foi
encontrado no Galaxy Book usado para desenvolver o applet.

O ícone do painel usa velocímetros SVG incluídos no próprio aplicativo, com o
ponteiro em posições diferentes para `low-power`, `quiet`, `balanced` e
`performance`. Isso evita depender dos nomes de ícones disponíveis no tema
COSMIC. Um perfil desconhecido ou indisponível usa o ícone genérico de bateria.

O diagnóstico somente de leitura foi mantido como um binário separado em
`src/bin/diagnostic.rs`. No applet, o clique esquerdo abre os controles rápidos;
o clique direito abre o menu de contexto com **Configurações** e
**Diagnóstico do dispositivo**, além das preferências de idioma. O idioma pode
seguir o sistema ou ser escolhido manualmente entre **Português (Brasil)** e
**English**; essas opções aparecem diretamente no menu para evitar problemas
com submenus ao passar o ponteiro. No modo automático, somente `pt_BR` seleciona
português; qualquer outro locale seleciona inglês. A preferência manual é salva em
`$XDG_CONFIG_HOME/samsung-linux-control/language` ou, se a variável não estiver
definida, em `~/.config/samsung-linux-control/language`.
A janela de autenticação PolicyKit é do sistema e segue o locale do sistema,
independentemente da preferência manual do applet.

A tela de diagnóstico lista o dispositivo ACPI
Samsung e seu driver, perfis de energia, atributos do firmware, limites das
baterias e estado da luz do teclado; cada item informa se está disponível,
ausente ou se houve erro na leitura. **Atualizar** repete a consulta. A
interface e o binário de diagnóstico usam o mesmo módulo somente de leitura em
`src/diagnostics.rs`, que consulta arquivos e diretórios em `sysfs`.

O applet foi adicionado ao painel COSMIC pelo usuário. O arquivo
`resources/io.github.samsung-linux-control.desktop` declara o applet para o
COSMIC.

Para instalar ou atualizar o applet e seus componentes do sistema, execute:

```bash
bash scripts/install.sh
```

O script compila o serviço D-Bus, instala o applet e seu arquivo `.desktop` em
`~/.local`, instala o serviço e a política PolicyKit no host e recarrega a
configuração do D-Bus. É necessário ter Rust/Cargo instalado e autorizar `sudo`
para a parte do sistema. Execute o comando acima na raiz do repositório; de
outro diretório, informe o caminho completo para `scripts/install.sh`. A raiz
do projeto é localizada pelo próprio script.

Se o applet já estiver aberto no painel, remova-o e adicione-o novamente para
que o COSMIC inicie o binário atualizado.

### Serviço necessário para controlar recursos protegidos

O binário do applet não recebe privilégios. O serviço D-Bus instalado no host
roda como root somente quando ativado pelo D-Bus e pede autorização PolicyKit
para alterações protegidas. O instalador atualiza também o executável do
serviço, os arquivos de ativação D-Bus e as ações PolicyKit.

Antes de substituir o serviço, o instalador consulta o proprietário do nome no
D-Bus, confirma que o PID é o processo root `/usr/libexec/battery-service`,
envia `SIGTERM` e aguarda seu encerramento. Se não puder confirmar a identidade
ou o processo não sair em 10 segundos, a atualização é interrompida sem forçar
o encerramento. Depois da instalação, o D-Bus iniciará a nova versão na próxima
chamada; não é necessário reiniciar o computador.

O serviço aceita somente nomes de bateria no formato `BAT` seguido por dígitos
e valores de 80% a 95%, ou `100` para desativar. As alterações de limite,
perfil de energia, atributos de firmware e luz do teclado usam ações PolicyKit
separadas. Valores só são escritos dentro das opções anunciadas pelo firmware
ou dos limites informados pelo driver. Se o serviço não estiver instalado ou
se o hardware não expuser um atributo, o applet mostra o erro ou oculta o
controle, sem simular sucesso.

O applet fica em `~/.local/bin`. Esse diretório precisa estar no `PATH` da
sessão para que o COSMIC encontre o comando declarado em `Exec=`. Só a
instalação do applet é por usuário; o serviço e as políticas do host requerem
`sudo`.

Para remover a instalação local:

1. Remova o applet do painel COSMIC, se tiver sido adicionado.
2. Desinstale o executável e remova somente o arquivo `.desktop` do applet:

```bash
cargo uninstall --root "$HOME/.local" samsung-linux-control
rm -f "$HOME/.local/share/applications/io.github.samsung-linux-control.desktop"
```

Para remover também o serviço opcional de controle de bateria:

```bash
sudo rm -f /usr/libexec/battery-service
sudo rm -f /usr/share/dbus-1/system-services/io.github.samsung_linux_control.service
sudo rm -f /usr/share/dbus-1/system.d/io.github.samsung_linux_control.conf
sudo rm -f /usr/share/polkit-1/actions/io.github.samsung_linux_control.policy
sudo systemctl reload dbus.service
```

Isso não remove o código-fonte nem os arquivos do projeto. Opcionalmente, execute
`cargo clean` dentro do repositório para apagar apenas os artefatos compilados
em `target/`. O cache global de dependências do Cargo permanece no computador.

Leituras observadas durante a investigação:

- Kernel informado: `7.2.15-76070215-generic`.
- Identificador ACPI encontrado: `SAM0430`.
- Driver observado no barramento `platform`: `samsung-galaxybook`.
- Perfis anunciados: `low-power`, `quiet`, `balanced` e `performance`.
- Perfil atual observado: `balanced`.
- Para `BAT1`, o atributo de limite de carga foi lido como `100`. Na
  documentação do driver, `100` representa o limite desativado; isso não
  comprova, por si só, a operação física do recurso.
- O LED padrão da luz de teclado Galaxy Book não foi encontrado nessa leitura.

Uma busca inicial com `find` não localizou o atributo da bateria porque as
entradas em `/sys/class/power_supply` são links simbólicos e o `find` não os
segue por padrão. O protótipo conseguiu ler o atributo diretamente.

Esses resultados são observações deste sistema e não devem ser tratados como
uma lista de recursos garantidos para outros modelos.

## Plano de desenvolvimento

O plano é intencionalmente incremental. Em cada etapa, entenderemos o conceito,
faremos uma alteração pequena, validaremos e registraremos o resultado.

1. Validar o registro e a abertura do applet no painel COSMIC.
2. Separar descoberta de capacidades da interface e representar recursos
   ausentes sem presumir suporte pelo modelo.
3. Implementar e testar, um por vez, a leitura e o controle dos recursos
   prioritários: perfis, limite de carga e ligar ao abrir a tampa.
4. Validar o serviço D-Bus/PolicyKit e a permissão de comunicação com ele numa
   compilação Flatpak.
5. Considerar integrações para GNOME e KDE depois da versão COSMIC inicial.

O esqueleto segue como referência o
[template oficial de applets COSMIC](https://github.com/pop-os/cosmic-applet-template).

## Segurança e Flatpak

O applet não executa como root e não recebe acesso direto a `sysfs`. Para um
pacote Flatpak, será necessário permitir a comunicação com o serviço do host
usando `--system-talk-name=io.github.samsung_linux_control`; o serviço e a ação
PolicyKit precisam ser instalados no host separadamente. Essa integração ainda
precisa ser validada numa compilação Flatpak antes de considerar a distribuição
pronta.
