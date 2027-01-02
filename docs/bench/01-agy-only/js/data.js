window.NOVA_DATA = {
  brand: {
    name: 'Nova Studio',
    tagline: 'Independent digital product and brand studio based in Portland, Oregon.',
    email: 'hello@novastudio.design',
    phone: '+1 (503) 555-0194',
    addressLine1: '548 NW Flanders St, Suite 300',
    addressLine2: 'Portland, OR 97209',
    hours: 'Monday to Friday, 09:00 to 18:00 PT'
  },

  nav: [
    { id: 'home', label: 'Home', href: 'index.html' },
    { id: 'about', label: 'About', href: 'about.html' },
    { id: 'services', label: 'Services', href: 'services.html' },
    { id: 'portfolio', label: 'Portfolio', href: 'portfolio.html' },
    { id: 'contact', label: 'Contact', href: 'contact.html' }
  ],

  categories: [
    { id: 'all', label: 'All Work' },
    { id: 'brand', label: 'Brand Identity' },
    { id: 'product', label: 'Product Design' },
    { id: 'web', label: 'Web Engineering' },
    { id: 'systems', label: 'Design Systems' }
  ],

  projects: [
    {
      id: 'kestrel-audio',
      title: 'Kestrel Audio',
      client: 'Kestrel Acoustics Ltd.',
      year: '2026',
      category: 'web',
      categoryLabel: 'Web Engineering',
      featured: true,
      wide: true,
      image: 'assets/images/work-kestrel.jpg',
      alt: 'Kestrel Audio anodized aluminum wireless studio monitor speaker on a travertine plinth',
      summary: 'Direct-to-listener commerce flagship and interactive acoustic room planner for an independent speaker maker.',
      challenge: 'Kestrel needed a storefront that conveyed the physical precision of machined aluminum monitors while guiding home engineers to pick the right speaker size for their studio.',
      solution: 'We engineered a sub-second static storefront with an interactive room-dimension calculator, calibrated acoustic frequency previews, and a streamlined checkout flow.',
      outcome: '41% higher cart completion across desktop and mobile compared to their prior Shopify theme over the first 90 days.',
      deliverables: ['Flagship Web Architecture', 'Room Sizing Tool', 'Editorial Art Direction', 'Checkout Optimization']
    },
    {
      id: 'meridian-treasury',
      title: 'Meridian Treasury',
      client: 'Meridian Financial Group',
      year: '2026',
      category: 'product',
      categoryLabel: 'Product Design',
      featured: true,
      wide: false,
      image: 'assets/images/work-meridian.jpg',
      alt: 'Silver laptop on a stone desk displaying the Meridian Treasury light-mode corporate finance workspace',
      summary: 'Multi-entity cash visibility and wire approval workspace redesigned for mid-market finance teams.',
      challenge: 'CFOs and controllers struggled with fragmented spreadsheets and slow multi-currency reconciliation across 14 regional bank accounts.',
      solution: 'We restructured the navigation around daily liquidity tasks, introduced tabular balance sheets with keyboard triage, and simplified dual-approval workflows.',
      outcome: 'Reduced daily reconciliation time from 48 minutes to 14 minutes across 62 pilot accounts in Q3 2026.',
      deliverables: ['Product Architecture', 'Interface Design', 'Interactive Prototyping', 'Usability Testing']
    },
    {
      id: 'verve-roasters',
      title: 'Verve Roasters',
      client: 'Verve Coffee Collective',
      year: '2025',
      category: 'brand',
      categoryLabel: 'Brand Identity',
      featured: true,
      wide: false,
      image: 'assets/images/work-verve.jpg',
      alt: 'Minimalist matte stone-white and charcoal coffee packaging boxes with vermilion seal bands on limestone',
      summary: 'Packaging architecture, origin typography system, and retail launch identity for a Pacific Northwest roaster.',
      challenge: 'As Verve expanded from two cafes to 180 grocery locations, their original hand-stamped bags lost legibility on crowded retail shelves.',
      solution: 'We built a color-coded carton system anchored by crisp Swiss origin tables, recyclable matte boards, and a distinctive vermilion roast seal.',
      outcome: 'Retail sell-through rose 29% across 40 regional grocers within 12 weeks of shelf rollout.',
      deliverables: ['Visual Identity', 'Packaging System', 'Typography Guidelines', 'Retail Signage']
    },
    {
      id: 'forma-os',
      title: 'Forma OS',
      client: 'Forma Cloud Systems',
      year: '2026',
      category: 'systems',
      categoryLabel: 'Design Systems',
      featured: false,
      wide: false,
      image: 'assets/images/work-forma.jpg',
      alt: 'Overhead view of Forma OS typographic specimen sheets, frosted grid rulers, and architectural color chips',
      summary: 'Multi-brand OKLCH token pipeline and accessible UI component library serving four engineering squads.',
      challenge: 'Four acquired B2B tools shipped inconsistent patterns, mismatched contrast ratios, and duplicated CSS across separate repositories.',
      solution: 'We unified 48 core primitives with strict WCAG 2.2 AA light and dark token pairs, automated Figma-to-CSS token sync, and concise documentation.',
      outcome: 'Cut UI implementation time by 34% per feature sprint and eliminated 118 accessibility regressions.',
      deliverables: ['Design Token Architecture', '48 Accessible Components', 'Documentation Portal', 'Team Workshops']
    },
    {
      id: 'solis-grid',
      title: 'Solis Grid',
      client: 'Solis Microgrid Corp.',
      year: '2025',
      category: 'brand',
      categoryLabel: 'Brand Identity',
      featured: false,
      wide: false,
      image: 'assets/images/work-solis.jpg',
      alt: 'Open Solis Grid architectural monograph book and brushed anodized signage samples on pale concrete',
      summary: 'Corporate identity, technical publication standards, and hardware enclosure markings for a commercial microgrid operator.',
      challenge: 'Solis was pitching municipal energy boards with technical slide decks and inconsistent industrial labels that understated their engineering maturity.',
      solution: 'We established a restrained editorial system covering field enclosure stencils, municipal proposal monographs, and an investor-ready web presence.',
      outcome: 'Supported three municipal contract wins totaling 18.4 MW of distributed storage capacity.',
      deliverables: ['Brand Strategy', 'Industrial Stencil System', 'Monograph Templates', 'Marketing Website']
    },
    {
      id: 'veloce-mobility',
      title: 'Veloce Mobility',
      client: 'Veloce Urban Vehicles',
      year: '2026',
      category: 'product',
      categoryLabel: 'Product Design',
      featured: false,
      wide: true,
      image: 'assets/images/work-veloce.jpg',
      alt: 'Close-up of a matte charcoal electric bicycle handlebar with a flush circular OLED navigation display',
      summary: 'Glanceable handlebar OLED cockpit interface and iOS companion app for an urban electric commuter bicycle.',
      challenge: 'Riders needed turn-by-turn cues and battery range estimates legible in direct midday sun without taking their hands off the grips.',
      solution: 'We designed high-contrast single-glance vector telemetry for the circular handlebar display paired with silent haptic alerts and route sync in the companion app.',
      outcome: 'Rated 4.8 out of 5 in rider legibility trials across 120 urban commute test sessions.',
      deliverables: ['Embedded Cockpit UI', 'Companion Mobile App', 'Haptic Feedback Spec', 'Design QA']
    }
  ],

  services: [
    {
      id: 'brand-identity',
      index: '01',
      name: 'Brand Identity & Systems',
      tag: 'Strategy + Visuals',
      shortDesc: 'Visual language, typography, color architecture, and practical brand books built for digital-first companies.',
      description: 'We build clear, durable brand identities that work equally well on a 14-inch screen, a physical shipping carton, or an executive briefing.',
      projectPrice: '$18,000',
      projectCadence: 'Fixed scope, 5 to 7 weeks',
      retainerPrice: '$7,500',
      retainerCadence: 'Monthly partner, 3-month min',
      deliverables: [
        'Positioning workshop and verbal tone guide',
        'Logo suite, grid rules, and typographic hierarchy',
        'OKLCH color system verified for light and dark surfaces',
        'Digital brand book with Figma and production assets'
      ]
    },
    {
      id: 'product-design',
      index: '02',
      name: 'Digital Product Design',
      tag: 'UX + Interface',
      shortDesc: 'End-to-end interface architecture, workflows, and interactive prototypes for web applications and software tools.',
      description: 'From early discovery through shipped screens, we simplify dense workflows into calm, keyboard-friendly interfaces people enjoy using every day.',
      projectPrice: '$26,000',
      projectCadence: 'Fixed scope, 6 to 10 weeks',
      retainerPrice: '$11,000',
      retainerCadence: 'Monthly partner, 3-month min',
      deliverables: [
        'Information architecture and critical task mapping',
        'High-craft UI across desktop, tablet, and mobile states',
        'Clickable prototypes validated with real customers',
        'Edge-case specs for empty, loading, and error states'
      ]
    },
    {
      id: 'web-engineering',
      index: '03',
      name: 'Web Engineering & Motion',
      tag: 'Frontend + Performance',
      shortDesc: 'Fast, semantic marketing websites and interactive storefronts engineered for Core Web Vitals and accessibility.',
      description: 'We write clean, maintainable production code with crisp transitions, strict accessibility compliance, and zero unnecessary framework bloat.',
      projectPrice: '$22,000',
      projectCadence: 'Fixed scope, 5 to 8 weeks',
      retainerPrice: '$9,200',
      retainerCadence: 'Monthly partner, 3-month min',
      deliverables: [
        'Semantic HTML, layered CSS, and modular JavaScript',
        'WCAG 2.2 AA accessibility audit and keyboard QA',
        'Sub-second LCP tuning and responsive asset pipeline',
        'CMS integration and handover documentation'
      ]
    },
    {
      id: 'design-systems',
      index: '04',
      name: 'Design Systems & Audits',
      tag: 'Tokens + Governance',
      shortDesc: 'Tokenized component libraries, accessibility remediation, and shared standards that help product teams ship faster.',
      description: 'When growing teams outgrow ad-hoc styles, we audit existing interfaces and deliver a pragmatic system engineers actually want to adopt.',
      projectPrice: '$16,000',
      projectCadence: 'Fixed scope, 4 to 6 weeks',
      retainerPrice: '$8,000',
      retainerCadence: 'Monthly partner, 3-month min',
      deliverables: [
        'Interface inventory and contrast compliance audit',
        'Semantic design tokens synced between Figma and code',
        'Core component primitives with documented states',
        'Adoption workshops for design and frontend teams'
      ]
    }
  ],

  team: [
    {
      name: 'Maya Lindqvist',
      role: 'Founding Partner, Creative Direction',
      image: 'assets/images/team-maya.jpg',
      alt: 'Studio portrait of Maya Lindqvist, Founding Partner and Creative Director',
      bio: 'Twelve years leading brand architecture and editorial product systems in Copenhagen and Portland.'
    },
    {
      name: 'Dev Patel',
      role: 'Principal Product Designer',
      image: 'assets/images/team-dev.jpg',
      alt: 'Studio portrait of Dev Patel, Principal Product Designer',
      bio: 'Specializes in dense B2B workspaces, treasury software, and accessible interaction models.'
    },
    {
      name: 'Clara Okafor',
      role: 'Head of Engineering',
      image: 'assets/images/team-clara.jpg',
      alt: 'Studio portrait of Clara Okafor, Head of Engineering',
      bio: 'Frontend architect focused on design token pipelines, Core Web Vitals, and resilient web standards.'
    },
    {
      name: 'Tomas Herrera',
      role: 'Brand & Motion Lead',
      image: 'assets/images/team-tomas.jpg',
      alt: 'Studio portrait of Tomas Herrera, Brand and Motion Lead',
      bio: 'Crafts Swiss typographic systems, packaging grids, and tactile micro-interactions.'
    }
  ]
};
