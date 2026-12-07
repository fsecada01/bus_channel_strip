import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
  site: 'https://fsecada01.github.io',
  base: '/bus_channel_strip',
  integrations: [
    starlight({
      title: 'Bus Channel Strip',
      description: 'Seven classic processors plus a hidden master-end polish coat. One signal chain. Mix, compress, shape, widen, maximize, and polish — with analog transformer character.',
      social: {
        github: 'https://github.com/fsecada01/bus_channel_strip',
      },
      customCss: ['./src/styles/custom.css'],
      editLink: {
        baseUrl: 'https://github.com/fsecada01/bus_channel_strip/edit/main/site/',
      },
      lastUpdated: true,
      favicon: '/bus_channel_strip/favicon.svg',
      sidebar: [
        { label: 'Overview', link: '/' },
        { label: 'Getting Started', link: '/install/' },
        { label: 'Meters, Trims and Graphs', link: '/meters/' },
        {
          label: 'Modules',
          items: [
            { label: 'Signal Chain', link: '/modules/' },
            { label: 'API5500 EQ', link: '/modules/api5500/' },
            { label: 'ButterComp2', link: '/modules/buttercomp2/' },
            { label: 'Pultec EQ', link: '/modules/pultec/' },
            { label: 'Dynamic EQ', link: '/modules/dynamic_eq/' },
            { label: 'Transformer', link: '/modules/transformer/' },
            { label: 'Haas', link: '/modules/haas/' },
            { label: 'Punch', link: '/modules/punch/' },
            { label: 'Sheen (master-end polish)', link: '/modules/sheen/' },
          ],
        },
        {
          label: 'Techniques & Presets',
          items: [
            { label: 'Settings & Techniques', link: '/presets/techniques/' },
            { label: 'Genre Signal Chains', link: '/presets/genres/' },
            { label: 'Instrument Buses', link: '/presets/buses/' },
          ],
        },
        {
          label: 'Developer Reference',
          collapsed: true,
          items: [
            { label: 'Architecture', link: '/architecture/' },
            { label: 'Parameter Reference', link: '/parameters/' },
            { label: 'Contributing', link: '/contributing/' },
          ],
        },
        {
          label: 'Release Notes',
          items: [
            { label: 'Changelog', link: '/changelog/' },
            { label: 'v2.0 Roadmap', link: '/roadmap/' },
          ],
        },
      ],
    }),
  ],
});
