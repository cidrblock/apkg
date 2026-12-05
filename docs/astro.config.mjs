// apkg documentation site (Starlight), published to
// https://cidrblock.github.io/apkg/ by .github/workflows/docs.yml.
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
    site: 'https://cidrblock.github.io',
    base: '/apkg',
    integrations: [
        starlight({
            title: 'apkg',
            description:
                'One tool for packaging, distributing and developing Ansible content: publish to and install from Galaxy, Automation Hub or your OCI registry.',
            logo: { src: './src/assets/logo.svg' },
            favicon: '/favicon.svg',
            social: [
                { icon: 'github', label: 'GitHub', href: 'https://github.com/cidrblock/apkg' },
            ],
            editLink: { baseUrl: 'https://github.com/cidrblock/apkg/edit/main/docs/' },
            lastUpdated: true,
            customCss: [
                '@fontsource/red-hat-display/400.css',
                '@fontsource/red-hat-display/700.css',
                '@fontsource/red-hat-text/400.css',
                '@fontsource/red-hat-text/500.css',
                '@fontsource/red-hat-text/700.css',
                '@fontsource/red-hat-mono/400.css',
                '@fontsource/red-hat-mono/700.css',
                './src/styles/custom.css',
            ],
            sidebar: [
                {
                    label: 'Getting started',
                    items: [
                        { slug: 'getting-started/overview' },
                        { slug: 'getting-started/installation' },
                        { slug: 'getting-started/quick-start-ee' },
                        { slug: 'getting-started/quick-start-dev' },
                    ],
                },
                {
                    label: 'Publishing',
                    items: [
                        { slug: 'publishing/build-and-publish' },
                        { slug: 'publishing/collections' },
                        { slug: 'publishing/multi-arch' },
                        { slug: 'publishing/toolchain' },
                        { slug: 'publishing/ci' },
                    ],
                },
                {
                    label: 'Installing collections',
                    items: [
                        { slug: 'installing/install' },
                        { slug: 'installing/sources' },
                        { slug: 'installing/requirements' },
                        { slug: 'installing/environments' },
                        { slug: 'installing/isolation' },
                        { slug: 'installing/managing' },
                    ],
                },
                {
                    label: 'ade compatibility',
                    items: [{ slug: 'ade/command-line' }, { slug: 'ade/comparison' }],
                },
                {
                    label: 'Reference',
                    items: [
                        { slug: 'reference/cli' },
                        { slug: 'reference/configuration' },
                        { slug: 'reference/environment' },
                        { slug: 'reference/registry-layout' },
                        { slug: 'reference/updates' },
                    ],
                },
                {
                    label: 'Design and development',
                    items: [
                        { slug: 'design/architecture' },
                        { slug: 'design/install' },
                        { slug: 'design/content-types' },
                        { slug: 'design/roadmap' },
                        { slug: 'development/contributing' },
                    ],
                },
            ],
        }),
    ],
});
