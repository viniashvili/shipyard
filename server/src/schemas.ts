/** JSON Schemas passed to `claude --json-schema`. These are what make handoffs machine-checkable. */

export const criteriaSchema = {
  type: 'object',
  properties: {
    acceptanceCriteria: {
      type: 'array',
      minItems: 1,
      items: {
        type: 'object',
        properties: {
          id: { type: 'string', description: 'AC-1, AC-2, …' },
          text: { type: 'string', description: 'Observable, testable statement' },
        },
        required: ['id', 'text'],
      },
    },
    summary: { type: 'string' },
  },
  required: ['acceptanceCriteria'],
};

export const tasksSchema = (agentNames: string[]) => ({
  type: 'object',
  properties: {
    tasks: {
      type: 'array',
      minItems: 1,
      items: {
        type: 'object',
        properties: {
          id: { type: 'string', description: 'short kebab-case id, unique' },
          title: { type: 'string' },
          description: { type: 'string', description: 'self-contained instructions incl. file ownership and tests' },
          agent: { type: 'string', enum: agentNames },
          dependsOn: { type: 'array', items: { type: 'string' } },
          covers: { type: 'array', items: { type: 'string' }, description: 'acceptance criterion ids' },
        },
        required: ['id', 'title', 'description', 'agent', 'dependsOn', 'covers'],
      },
    },
    summary: { type: 'string' },
  },
  required: ['tasks'],
});

export const verdictSchema = {
  type: 'object',
  properties: {
    criteria: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          id: { type: 'string' },
          status: { type: 'string', enum: ['pass', 'fail'] },
          evidence: { type: 'string', description: 'command run + relevant output, or test name' },
        },
        required: ['id', 'status', 'evidence'],
      },
    },
    summary: { type: 'string' },
  },
  required: ['criteria', 'summary'],
};

export const triageSchema = (workflows: string[], optionalStages: string[]) => ({
  type: 'object',
  properties: {
    workflow: { type: 'string', enum: workflows },
    skipStages: { type: 'array', items: optionalStages.length ? { type: 'string', enum: optionalStages } : { type: 'string' } },
    reasoning: { type: 'string' },
  },
  required: ['workflow', 'skipStages', 'reasoning'],
});
