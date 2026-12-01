/** The help page opened on a topic contributed to the `help.topics` slot. */
export const helpTopicHref = (basePath: string, topic: string) =>
  `${basePath}/help?topic=${encodeURIComponent(topic)}`

/** The help page's own topic: a trial request, pre-filled with the product's name. */
export const TRIAL_TOPIC = 'trial'

export const trialRequestHref = (basePath: string, productCode?: string) =>
  `${helpTopicHref(basePath, TRIAL_TOPIC)}${productCode ? `&product=${encodeURIComponent(productCode)}` : ''}`
