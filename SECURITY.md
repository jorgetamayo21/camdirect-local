# Seguridad

## Versiones

Proyecto en pre-release. No hay versiones soportadas todavía.

## Reportar

Usar GitHub Security Advisories del repositorio. No abrir un issue público con
detalles sensibles.

## Reglas

- No commitear `CAM_PASS`, `device_password`, cookies, tokens ni HAR/PCAP.
- No commitear vídeo, snapshots ni frames de la cámara.
- La contraseña local vive en `~/.config/wifi_cam.env` (600), fuera del repo.
- La configuración futura de la app vivirá en
  `~/.config/camdirect-local/config.toml` (600).
- No exponer la cámara a internet ni abrir puertos del router.
- La app es LAN-only.
- Antes de publicar el repo, reemplazar IP, MAC, ID P2P y datos del host por
  placeholders.

## Alcance

La app habla con la cámara del usuario en su red local. No incluye nube, relay
P2P ni telemetría.
