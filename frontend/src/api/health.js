import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

export const getHealth = () => request(ENDPOINTS.health)
