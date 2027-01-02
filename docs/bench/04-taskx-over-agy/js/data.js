window.NOVA_DATA = {
  nav: [
    { id: 'home', label: 'Home', href: 'index.html' },
    { id: 'about', label: 'About', href: 'about.html' },
    { id: 'services', label: 'Services', href: 'services.html' },
    { id: 'portfolio', label: 'Portfolio', href: 'portfolio.html' },
    { id: 'contact', label: 'Contact', href: 'contact.html' }
  ],

  categories: [
    { id: 'all', label: 'All work' },
    { id: 'product', label: 'Product Design' },
    { id: 'brand', label: 'Brand Systems' },
    { id: 'engineering', label: 'Web Engineering' },
    { id: 'systems', label: 'Design Systems' }
  ],

  projects: [
    {
      id: 'kestrel-climate',
      title: 'Kestrel Grid Telemetry',
      client: 'Kestrel Climate',
      year: '2026',
      category: 'product',
      categoryLabel: 'Product Design',
      featured: true,
      image: 'assets/images/project-kestrel.jpg',
      alt: 'Aluminum desktop display on a stone desk showing the Kestrel Climate clean-energy grid analytics interface',
      summary: 'Real-time dispatch and battery storage monitoring console built for regional grid operators managing distributed solar capacity.',
      metric: '38% faster anomaly triage across 14 regional stations',
      challenge: 'Grid engineers had to cross-reference four legacy SCADA views during peak load swings, causing alert fatigue and delayed load-balancing decisions.',
      solution: 'We unified live generation, reserve margins, and regional voltage alerts into one dense, high-contrast operational workspace with keyboard-first triage workflows.',
      outcomes: [
        '38% reduction in mean time to acknowledge grid anomalies',
        '100% WCAG AA contrast verified across control room lighting modes',
        'Deployed to 14 regional balancing authorities in 12 weeks'
      ],
      deliverables: ['Product Architecture', 'Interface Design', 'Data Visualization', 'Front-End Prototype']
    },
    {
      id: 'marlowe-roasters',
      title: 'Marlowe Origin System',
      client: 'Marlowe Roasters',
      year: '2026',
      category: 'brand',
      categoryLabel: 'Brand Systems',
      featured: true,
      image: 'assets/images/project-marlowe.jpg',
      alt: 'Minimalist embossed coffee pouches, ceramic pour-over vessel, and tasting cards arranged on pale travertine',
      summary: 'Tactile packaging architecture, origin typography, and direct-to-consumer subscription storefront for a specialty roastery.',
      metric: '+44% recurring subscription retention at 90 days',
      challenge: 'Marlowe expanded from wholesale cafes to national direct subscriptions, but their fragmented packaging and checkout flow confused first-time buyers.',
      solution: 'We created a modular roast-lot label grammar paired with a calm, two-step roast selector that maps flavor notes directly from the bag to the digital cart.',
      outcomes: [
        '44% lift in 90-day recurring subscriber retention',
        '29% increase in average order value on first checkout',
        '18% reduction in packaging print unit cost through standardized dies'
      ],
      deliverables: ['Visual Identity', 'Packaging System', 'E-Commerce UX', 'Art Direction']
    },
    {
      id: 'veridian-ledger',
      title: 'Veridian Treasury Portal',
      client: 'Veridian Financial',
      year: '2025',
      category: 'engineering',
      categoryLabel: 'Web Engineering',
      featured: true,
      image: 'assets/images/project-veridian.jpg',
      alt: 'Brushed aluminum laptop on an oak desk displaying the Veridian treasury management table interface',
      summary: 'High-throughput multi-currency cash management web application engineered for mid-market finance teams.',
      metric: '99.98% uptime and 110ms median route transition',
      challenge: 'Finance controllers managing accounts across six currencies faced sluggish table renders and brittle reconciliation exports during month-end close.',
      solution: 'We re-engineered the client architecture with virtualized tabular ledgers, deterministic keyboard navigation, and instant server-verified audit exports.',
      outcomes: [
        '110ms median client transition across 50,000+ ledger rows',
        '6.5 hours saved per controller during monthly reconciliation',
        'Zero critical accessibility findings in external enterprise audit'
      ],
      deliverables: ['Front-End Architecture', 'Performance Engineering', 'Accessible Data Tables', 'API Integration']
    },
    {
      id: 'solis-mobility',
      title: 'Solis Daily Movement',
      client: 'Solis Health Labs',
      year: '2025',
      category: 'product',
      categoryLabel: 'Product Design',
      featured: false,
      image: 'assets/images/project-solis.jpg',
      alt: 'Frameless smartphone on a travertine block showing the Solis daily movement tracking interface',
      summary: 'Adaptive physical therapy and mobility companion app helping recovering athletes follow guided daily sessions.',
      metric: '72% weekly program completion rate across 60k users',
      challenge: 'Patients routinely abandoned rehabilitation routines after week two because clinical instruction sheets felt opaque and failed to reflect daily recovery.',
      solution: 'We designed an understated, distraction-free session player with tactile progress cues, pain-threshold check-ins, and clinician progress digests.',
      outcomes: [
        '72% weekly completion rate compared to 41% baseline',
        '4.9 average rating across 3,400 verified patient reviews',
        'Adopted by 28 orthopedic clinics across Texas and Colorado'
      ],
      deliverables: ['Mobile UX Design', 'Interaction Patterns', 'Usability Testing', 'Clinical Portal']
    },
    {
      id: 'arbor-lighting',
      title: 'Arbor Architectural Flagship',
      client: 'Arbor Studio Objects',
      year: '2025',
      category: 'engineering',
      categoryLabel: 'Web Engineering',
      featured: false,
      image: 'assets/images/project-arbor.jpg',
      alt: 'Sculptural brushed-brass and frosted-glass pendant lamp hanging in a sunlit limewash gallery',
      summary: 'Editorial digital catalog and trade specification configurator for bespoke architectural luminaires.',
      metric: '2.1x trade specification inquiries within 60 days',
      challenge: 'Interior architects needed accurate photometric IES files, brass finish pairings, and drop-rod dimensions without waiting days for manual PDF packets.',
      solution: 'We engineered a fast static-first catalog with live finish specification sheets, instant downloadable CAD/IES bundles, and sub-second image delivery.',
      outcomes: [
        '2.1x growth in qualified trade specification inquiries',
        '0.9s Largest Contentful Paint on 4G mobile connections',
        'Self-serve spec downloads reduced sales back-and-forth by 52%'
      ],
      deliverables: ['Web Engineering', 'Spec Configurator', 'Editorial Layout', 'Core Web Vitals']
    },
    {
      id: 'kora-acoustics',
      title: 'Kora Unified Design System',
      client: 'Kora Audio Hardware',
      year: '2026',
      category: 'systems',
      categoryLabel: 'Design Systems',
      featured: false,
      image: 'assets/images/project-kora.jpg',
      alt: 'Overhead view of a matte-charcoal and brushed-aluminum Kora audio interface with knurled dials on stone',
      summary: 'Cross-platform token architecture and component library spanning embedded OLED displays, desktop DSP software, and web.',
      metric: '48 accessible components shipped to 4 product squads',
      challenge: 'Kora hardware firmware, desktop mixer software, and web documentation drifted into three incompatible visual languages and duplicated engineering work.',
      solution: 'We established a shared OKLCH token pipeline and documented 48 strict accessible UI primitives backed by automated contrast and keyboard test checks.',
      outcomes: [
        '48 shared components powering 4 product engineering squads',
        '55% faster UI delivery on the Kora Studio 3.0 desktop launch',
        'Unified light, dark, and low-glare studio display themes'
      ],
      deliverables: ['Design Tokens', 'Component Library', 'Documentation Site', 'Accessibility Audit']
    }
  ],

  services: [
    {
      id: 'brand',
      name: 'Brand Systems',
      tag: 'Identity & Voice',
      featured: false,
      summary: 'Clear visual identity systems, typography rules, and practical brand guidelines designed to hold up across digital products and print.',
      fixedPrice: '$18,000',
      fixedCadence: 'fixed scope',
      retainerPrice: '$6,500',
      retainerCadence: 'per month',
      timeline: '4 to 6 weeks',
      deliverables: [
        'Positioning workshop and verbal identity guide',
        'Logo suite, grid rules, and color token palette',
        'Typography system and art direction guidelines',
        'Digital asset kit for web, social, and pitch decks'
      ]
    },
    {
      id: 'product',
      name: 'Product Design',
      tag: 'Most Requested',
      featured: true,
      summary: 'End-to-end UX architecture, interactive prototyping, and high-craft UI design for web applications, SaaS tools, and mobile products.',
      fixedPrice: '$28,000',
      fixedCadence: 'fixed scope',
      retainerPrice: '$11,000',
      retainerCadence: 'per month',
      timeline: '6 to 10 weeks',
      deliverables: [
        'User research synthesis and core workflow mapping',
        'Interactive prototypes validated with target users',
        'Complete responsive UI specs with edge states',
        'Direct engineering handoff and weekly QA reviews'
      ]
    },
    {
      id: 'engineering',
      name: 'Web Engineering',
      tag: 'Performance & Accessibility',
      featured: false,
      summary: 'Production front-end architecture and marketing platforms engineered for sub-second loads, clean semantics, and WCAG 2.2 AA compliance.',
      fixedPrice: '$24,000',
      fixedCadence: 'fixed scope',
      retainerPrice: '$9,500',
      retainerCadence: 'per month',
      timeline: '5 to 8 weeks',
      deliverables: [
        'Semantic HTML, modular CSS, and strict TypeScript',
        'Accessible interactive components and forms',
        'Core Web Vitals optimization and asset pipelines',
        'Automated deployment setup and documentation'
      ]
    },
    {
      id: 'systems',
      name: 'Design Systems',
      tag: 'Scale & Governance',
      featured: false,
      summary: 'Multi-theme token pipelines and reusable component libraries that eliminate visual drift and help product teams ship faster.',
      fixedPrice: '$22,000',
      fixedCadence: 'fixed scope',
      retainerPrice: '$8,500',
      retainerCadence: 'per month',
      timeline: '5 to 7 weeks',
      deliverables: [
        'Token architecture for color, spacing, and motion',
        'Accessible UI primitive library in Figma and code',
        'Usage documentation and contribution workflow',
        'Team onboarding workshop and pairing sessions'
      ]
    }
  ],

  team: [
    {
      name: 'Elena Vance',
      role: 'Founder & Creative Director',
      image: 'assets/images/team-elena.jpg',
      alt: 'Portrait of Elena Vance, Founder and Creative Director at Nova Studio',
      bio: 'Twelve years leading brand systems and editorial digital launches for climate, fintech, and hardware companies.'
    },
    {
      name: 'Marcus Chen',
      role: 'Principal Front-End Engineer',
      image: 'assets/images/team-marcus.jpg',
      alt: 'Portrait of Marcus Chen, Principal Front-End Engineer at Nova Studio',
      bio: 'Specializes in web performance, accessible component architecture, and resilient design-to-code pipelines.'
    },
    {
      name: 'Priya Nair',
      role: 'Head of Design Systems',
      image: 'assets/images/team-priya.jpg',
      alt: 'Portrait of Priya Nair, Head of Design Systems at Nova Studio',
      bio: 'Architects token frameworks and multi-platform UI foundations used by product squads across North America.'
    },
    {
      name: 'Jonas Lindqvist',
      role: 'Strategy & Research Partner',
      image: 'assets/images/team-jonas.jpg',
      alt: 'Portrait of Jonas Lindqvist, Strategy and Research Partner at Nova Studio',
      bio: 'Turns customer interviews, field observations, and operational data into crisp product roadmaps.'
    }
  ]
};
