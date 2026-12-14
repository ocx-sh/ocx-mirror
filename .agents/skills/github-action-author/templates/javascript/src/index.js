// src/index.js: the action's code. Replace EXAMPLE and read inputs with core.getInput (GHA-UNIT-03).
// Never build a shell string from an input: hand arguments to a child process as an array (execFile, spawn without a shell).
import * as core from '@actions/core'

const version = core.getInput('version')
const target = core.getInput('target', { required: true })
core.setOutput('result', `${target}@${version}`)
