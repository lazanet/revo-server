# -*- coding: utf-8 -*-
"""
Created on Sat Dec  5 20:42:41 2020

@author: Dell T7500_1
"""


import operator

#konami 4 byte key        
XOR_KEY = '\xa6\x77\x95\x7c'


def xorData(data, start=0):
    chars = []
    key_size = len(XOR_KEY)
    for i,c in enumerate(data):
        chars.append(chr(operator.xor(
            ord(XOR_KEY[(start+i) % key_size]), ord(c))))
    return ''.join(chars)

def parse2(data, port, origin):
    if port==3333:
        return
    if origin == 'server':   
        print ("[{}({})] {}".format(origin, port, xorData(data)))
        #print ("[{}({})] {}".format(origin, port, xorData(data.encode('hex'))))
        
    if origin == 'client':
         print ("[{}({})] {}".format(origin, port, xorData(data)))
        #print ("[{}({})] {}".format(origin, port, xorData(data.encode('hex'))))

