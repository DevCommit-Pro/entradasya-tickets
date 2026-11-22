# Tickets — Rust / Axum

Entradas lógicas en memoria, conforme a §§10, 14.3 y 20.6 del contrato. **PDF y QR siguen pendientes**, sin archivos ficticios haciéndose pasar por entregables reales.

## Ejecutar

```sh
cp .env.example .env
# Configurar los mismos JWT_SECRET de auth e INTERNAL_API_KEY de events.
set -a
source .env
set +a
cargo run --locked
```

Escucha en 127.0.0.1:4005. No carga .env automáticamente. Variables: PORT (4005 por defecto), JWT_SECRET e INTERNAL_API_KEY obligatorios (mínimo 32 bytes), EVENTS_URL (obligatorio, origen http(s) sin path/query/credenciales), HTTP_TIMEOUT_MS (2000 por defecto, 1–5000), RUST_LOG (info por defecto).

Health comprueba estado local de memoria y declara events:not_checked; no promete disponibilidad de todas las operaciones dependientes. Listas/consulta/emisión no necesitan events activo. Primer ingreso, contexto, conteos y auditoría requieren consulta de contexto de events. Cliente HTTP con timeout total y de conexión, sin redirecciones, respuesta limitada a 5 MiB y sin logs de secretos.

## Endpoints públicos

Todos salvo health validan JWT HS256/expiración/claims localmente; no llaman a auth. Solo dueño del recurso (sub == userId), sin privilegio especial para organizador/portero sobre compras ajenas.

| Método | Ruta | Resultado |
|---|---|---|
| GET | /health | 200 estado local |
| GET | /tickets/mine | 200 Ticket[], todos los estados, por fecha del evento |
| GET | /tickets/{id} | 200 Ticket o 404 ajeno/inexistente |
| GET | /tickets/{id}/pdf | Tras validar dueño, **501 feature_not_implemented**; pendiente |

El PDF pendiente devuelve JSON de error, nunca application/pdf ni un archivo vacío. No se considera cumplimiento de §10.5. El frontend deberá tratar esa funcionalidad como pendiente hasta la fase acordada.

## Endpoints internos

Todos requieren X-Internal-Key, no un JWT público:

- POST /internal/tickets/issue: body IssueInput de §14.3. Primera emisión 201 `{tickets:[...]}`; repetición equivalente 200 con mismos IDs y estados actuales. Payload diferente para orderId ya emitido → 409 idempotency_conflict.
- GET /internal/tickets/by-code/{code}: 200 Ticket o 404. Normaliza mayúsculas/espacios externos.
- POST /internal/tickets/by-code/{code}/use: `{eventId,scanId,doormanId,doormanName}`; no acepta usedAt del caller.
- GET /internal/tickets/count?eventId=...: `{eventId,issued,used}`. issued cuenta valid+used, excluye cancelled.
- GET /internal/tickets/events/{eventId}/context: `{eventId,organizerId,status}` obtenido por HTTP desde events, incluso cuando el evento no tiene tickets.
- GET /internal/tickets/events/{eventId}/usages: array de consumos completos, más recientes primero. Incluye campos para reconstruir auditoría de checkin.

Evento conocido sin entradas → conteos cero. Evento inexistente → 404. Dependencia caída, timeout o respuesta no válida → 503 service_unavailable, no una entrada inválida inventada.

## Emisión y confianza

Una entrada por unidad (1–6). Snapshots de evento/titular, IDs UUID y códigos EY-XXXX-XXXX con alfabeto sin 0/O/1/I. Unicidad comprobada bajo mutex; se evitan bytes fijos de versión UUID al generar caracteres. Los códigos no son el PDF ni el QR: su representación visual se decidirá después.

El caller interno orders es responsable de comprobar pago aprobado y confirmar cupo antes de emitir. Tickets confía en esa operación interna autenticada; no consulta la memoria de orders/payments ni ofrece emisión pública. Un registro valid significa emitido por ese flujo, no una validación bancaria independiente.

No hay tickets semilla de compras inventadas. El servicio inicia vacío y orders lo poblará al completar compras; pruebas de bajo nivel pueden llamar issue usando exclusivamente datos ficticios. Reiniciar pierde tickets, usos e idempotencia.

## Consumo único y recuperación

Tickets es la fuente de verdad del consumo. En el primer intento consulta publicación del evento por HTTP **sin retener el mutex**; después vuelve a comprobar elegibilidad y registra status/usedAt/usage en una única sección crítica.

- Primer consumo: 200 `{ticket,usage}`. usedAt lo asigna el servidor.
- Mismo scanId/code/evento/portero: 200 mismo consumo conocido, incluso si events cayó después; no agrega ingreso.
- scanId existente con otros parámetros: 409 idempotency_conflict.
- Otro scanId para entrada usada: 409 already_used con usedAt original en el nivel superior del JSON de error.
- Evento equivocado: 409 wrong_event; ticket/evento anulado o no publicado: 409 invalid; código inexistente: 404.

Usage incluye scanId, ticketId, code, eventId, usedAt, doormanId, doormanName, holderName y sectorName. Checkin podrá recuperar estos registros sin volver a permitir ingreso. Cada nuevo escaneo físico debe usar un scanId nuevo; solo reintentos internos del mismo intento conservan scanId. No existe transacción distribuida con events/checkin. La política de events impide cancelar compromisos confirmados; la correcta orquestación de orders es parte de la integración pendiente.

## Pruebas

```sh
cargo fmt --all --check
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```

Pruebas Tower sin puertos; dependencia events simulada mediante interfaz para probar respuestas y carreras. También se prueban construcción de URLs y parser del cliente HTTP real, sin ejecutar tráfico de red. Estos tests no sustituyen integración de HTTP entre procesos. No se ha probado frontend ni checkin completo.
