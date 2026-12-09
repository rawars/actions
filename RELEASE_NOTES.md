# Actions 0.1.4

Versión para instalaciones de un solo servidor Linux con Docker.

- Interfaz web y API en una imagen para `linux/amd64` y `linux/arm64`.
- Configuración inicial del administrador desde la web con contraseña de desbloqueo obtenida en el servidor.
- SQLite persistente y credenciales cifradas.
- GitHub App por instalación, selección de repositorios y detección de commits por consulta periódica.
- Pipelines `actions.yaml` / `actions.yml`: tests, construcción y despliegue con progreso y logs.
- Rollback a imágenes locales anteriores, gestión de imágenes, volúmenes y redes por proyecto.
- Logs, trazas, analítica web/HTTP y retención configurable con vista previa.
- Sesiones de GitHub cifradas que conservan su vencimiento original al reiniciar Actions.

## Cambios de esta versión

- Visor claro de ejecución con navegación por etapas, secciones desplegables, búsqueda y logs numerados.
- Estado y duración por etapa, selección conservada entre actualizaciones y controles adaptados a móvil.

## Instalación

Descarga `compose.release.yaml` y configura un archivo `.env` junto a él:

```dotenv
ACTIONS_VERSION=0.1.4
ACTIONS_PUBLIC_URL=http://localhost:8080
ACTIONS_DATA_DIR=/var/lib/actions
```

```sh
docker compose -f compose.release.yaml up -d
docker compose -f compose.release.yaml exec actions actions-api admin initial-password
```

Abre la interfaz y usa la contraseña inicial para configurar el administrador. El servicio escucha en `127.0.0.1:8080` del servidor. La instalación usa la red del host y su socket Docker; está diseñada para servidores Linux y repositorios de confianza.

Conserva `/var/lib/actions` y los volúmenes de las aplicaciones. No ejecutes varias instancias contra el mismo directorio. La limpieza automática empieza desactivada; no elimina volúmenes ni redes. Las actualizaciones desde el esquema SQLite 1 migran al 2; guarda una copia de los datos antes de actualizar y no uses una versión anterior sobre un esquema incompatible.

Los despliegues y el rollback se comprobaron en Ubuntu `amd64`. La publicación compila y comprueba el arranque de ambas arquitecturas en runners nativos; no se ha comprobado una instalación real en un servidor `arm64`.
