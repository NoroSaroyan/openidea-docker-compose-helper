# Docker Compose Helper

If two services publish `8080`, **Issues** links to both mappings. Open either line in YAML and choose **Show Context Actions** to preview a change to just the host port. The suggestion skips ports and ranges already declared in the file.

Open **Docker Compose Helper** from the right sidebar or the Tools menu.

- **Services** groups services by dependency order. Expand a service to see what it waits for and what depends on it. Select a profile to preview a different stack.
- **Ports** shows host addresses, port numbers, container targets and protocols. Search by service or port.
- **Issues** flags conflicting host ports, broken or circular dependencies, missing resources, duplicate container names and incompatible network settings.
- **In the editor**, complete references and `depends_on` options. Hover over a port to see conflicts. Highlight matching references or use Go to Definition. Preview a spelling correction or add a missing volume or network declaration.

Warnings update as you edit. Refresh the sidebar to read the latest changes. Use `/` to focus search and the arrow keys to switch tabs.

Works with `compose.yaml`, `docker-compose.yml`, both YAML extensions and named variants. Checks one file at a time. The editor checks services that start by default. The sidebar can include optional profiles. External files, environment values and live port availability are outside the check.

Runs locally. No Docker installation, daemon, network access or shell commands required.
