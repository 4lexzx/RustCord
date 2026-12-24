# Recon map: Discord (Android móvil)

Scope: las pantallas y patrones móviles de Discord para adaptar la UI móvil de RustCord (port personal, no se copia código ni assets de Discord; solo se observan patrones de interfaz en capturas públicas y en el propio teléfono del usuario).
For: uso personal del autor del port.
Date: 2026-12-24

Notas de términos: recon hecho solo desde la ficha pública de Play Store y la cuenta/dispositivo del usuario. Sin descomponer el APK, sin leer bundles ni APIs privadas. Las capturas de referencia viven en `replica/screens/` y nunca se distribuyen dentro de la app.

## Sources

| # | source | URL | notes |
| --- | --- | --- | --- |
| 1 | Play Store listing (screenshots) | https://play.google.com/store/apps/details?id=com.discord&hl=es_419 | 6 retrato + 6 paisaje descargadas a `screens/play_*.jpg` (2026-12-24) |
| 2 | Discord oficial en el teléfono del usuario | com.discord 359.24 Stable, Galaxy A34 | capturas `screens/device_S01..S16` (2026-12-24): lista DM, servidor, chat, preview de voz, menú de mensaje, perfil, info de canal/miembros, panel Tú |
| 3 | RustCord demo en el mismo teléfono | capturas en `../RustCord-scratch/f1/` | estado actual a comparar |

## Core loop

Entrar a un servidor o DM, leer/escribir en un canal de texto y saltar a voz con un toque.

## Screens

| ID | screen | route / how to reach | purpose | key components | states seen |
| --- | --- | --- | --- | --- | --- |
| S01 | Lista de DMs ("Messages") | icono Discord del rail | conversaciones directas | rail permanente (72dp) siempre visible, título "Messages", buscador, pill "Add Friends", botón + azul, tarjeta de actividad (jugando), filas DM (avatar, nombre, preview, hora), barra de usuario abajo (avatar, nombre, estado, campana con badge) — sin barra de pestañas en 359.24 | filled (device_S01, play_03) |
| S02 | Lista de canales de servidor | tocar servidor en el rail | navegar canales | rail permanente, nombre + chevron, buscador pill + botones añadir/eventos, categorías colapsables, filas de canal, barra de usuario abajo | filled (device_S08, play_04) |
| S03 | Chat de texto (servidor) | tocar canal # | leer/escribir | cabecera dos líneas (atras + #canal >, subtítulo "● N en línea"), buscador a la derecha, avatar+nombre coloreado+hora, embeds con borde de color, composer pill (+, gift, emoji, mic) | filled (device_S05/S06, play_01) |
| S04 | Preview de canal de voz | tocar canal de voz | decidir unirse | hoja inferior sobre la lista: cabecera (colapsar, pill con nombre >, invitar), estado vacío "¡Todavía no ha llegado nadie!" o participantes, barra inferior: mic (rojo), botón verde grande "Unirse a canal de voz", burbuja de chat | filled (device_S11, play_04) |
| S05 | Vista de llamada de voz | Join Voice | hablar/ver/stream | cabecera (v canal >, iconos volumen/invitar/chat), tiles de participantes en grid (nombre abajo-izquierda, borde verde al hablar, iconos de cámara/expandir), tile de actividad/stream ancho, barra de controles pill (video, mic, compartir, actividades, salir rojo) | filled (play_02, play_05) |
| S06 | Selector de expresiones | icono emoji del composer | insertar emoji/GIF/sticker | hoja inferior, tabs Emoji/GIFs/Stickers en pill segmentada, buscador, secciones (Top emojis, Favorites), fila de categorías | filled (play_01) |
| S07 | Amigos | pestaña Friends | ver amigos y actividad | tabs Online/All/Pending, buscador, filas con mensaje y menú | parcial (demo RustCord) |
| S08 | Perfil de usuario | tocar avatar/nombre | identidad y acciones | hoja inferior casi completa: banner, avatar con estado, pill de estado custom, nombre + badges, "N servidores en común", botón primario (Mensaje/Añadir app), sección Biografía con enlaces, Miembro desde | filled (device_S13) |
| S09 | Tú / Ajustes | barra de usuario (nombre) | cuenta y preferencias | página propia: X cerrar, avatar grande, nombre + chevron, username + badges, "Editar perfil", tabs (Principal/Tablero/Actividad…), tarjetas (ofertas, Orbs), pill inferior flotante (Misiones/Tienda/Nitro/Ajustes); en RustCord Ajustes hoy dos columnas estrechas | filled (device_S15) |
| S10 | Menú de mensaje (pulsación larga) | mantener presionado un mensaje | reaccionar/responder/copiar… | hoja inferior: fila de reacciones rápidas (emoji frecuentes + selector), grupos de acciones con divisores (Responder/Reenviar/Crear hilo · Copiar texto/Marcar no leídos/Marcar) | filled (device_S12) |
| S11 | Info del canal / Miembros | tocar título del canal | miembros y multimedia | cabecera (atras, icono + nombre + subtítulo "Canal de texto", buscador/campana/engranaje), tabs (Miembros/Multimedia/Fijados), botón "Invitar usuarios", secciones En línea/Desconectado con filas simples | filled (device_S14) |

## Flows

```
F01 Abrir un DM y escribir
    S01 -> S03 (composer) 
    happy path clicks: 2 (tocar DM, escribir)
    edge: teclado abierto (inset inferior), sin conexión
F02 Cambiar de servidor y canal
    S02 (cajón) -> S02 lista -> S03
    happy path clicks: 3
    edge: servidor con carpetas, canales ocultos, preview mode
F03 Unirse a voz
    S02 (tocar voz) -> S04 preview -> Join Voice -> S05
    happy path clicks: 2
    edge: permiso de micrófono denegado, canal lleno, sin permiso CONNECT
F04 Reaccionar a un mensaje
    S03 (pulsación larga) -> S10 -> reacción
    happy path clicks: 2
    edge: reacciones existentes (tocar chip), super reacciones
F05 Ver perfil de alguien
    S03/S11 (tocar avatar) -> S08
    happy path clicks: 1
    edge: usuario sin banner/roles, bot
```

## Components

| component | variants | states | used on |
| --- | --- | --- | --- |
| Cabecera de chat móvil | dos líneas: título (atras, icono, #nombre, chevron) + subtítulo (tema/actividad) | default | S03, S05 |
| Composer pill | + / gift / emoji / mic | vacío, escribiendo, replying | S03 |
| Barra de voz inferior | mic, Join Voice (verde, grande), chat | sin unirse / conectado | S04 |
| Barra de controles de llamada | video, mic, compartir, actividades, salir | mute on/off, compartiendo | S05 |
| Tile de participante | video, avatar, stream/actividad | hablando (borde verde), mute, cámara off | S05 |
| Tarjeta preview de voz | lista de participantes | — | S04 |
| Fila de canal | texto, voz, forum | seleccionado, no leído, mención, bloqueado | S02 |
| Fila DM | individual, grupo | no leído, actividad, typing | S01 |
| Hoja inferior (menús) | reacciones rápidas + acciones | — | S10, S06 |
| Barra de pestañas inferior | Chats, Amigos, Tú (según versión) | activo/inactivo | S01, S07, S09 |
| Rail de servidores | iconos 48dp, indicador, carpetas | seleccionado, no leído, mención | S02 (cajón) |

## Inferred data model

```
Guild        id, name, icon, banner, member_count, verified, owner_id
             evidence: S02 cabecera; confianza: alta
Channel      id, guild_id, name, type (text|voice|forum|category), topic, position, nsfw, parent_id
             evidence: S02, S03; confianza: alta
Message      id, channel_id, author_id, content, attachments, embeds, reactions[{emoji,count,me}], timestamp, edited, reply_to_id
             evidence: S03, S10; confianza: alta
User         id, username, global_name, avatar, banner, badges, status, activity, roles (por guild), premium_since
             evidence: S08, S01 actividad; confianza: alta
VoiceState   channel_id, user_id, mute, deaf, video, streaming
             evidence: S04, S05; confianza: alta
Reaction     emoji (unicode/custom), count, me
             evidence: S03; confianza: alta
```

Relationships: Guild 1-n Channel (categorías padre), Guild n-m User vía Member (roles), Channel 1-n Message, User 1-n VoiceState por canal.

## Feature matrix

See `features.csv`. Must: 9, should: 5, could: 3, skip: 3.

## Out of scope (cannot or should not be cloned)

- La red de usuarios de Discord y su contenido (servidores/usuarios ajenos).
- Assets con marca: logo, mascotas, ilustraciones y copy de marketing de Discord.
- Nitro como producto (precios, tienda y beneficios pagos de Discord).
- Conexiones de terceros dentro de Discord (juegos/actividades con licencia).
- API privada o endpoints no documentados: se usa el cliente de RustCord existente.

## Size

Screens 11, flows 5, entities 6. Hard parts: voz en tiempo real en Android (permiso micrófono + servicio), recon del layout actual exacto (depende de la versión instalada en el teléfono), teclado/IME. Size: M (adaptar UI por pantallas, sin reescribir el cliente).
